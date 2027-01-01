//! Player-visible facts, detached from the privileged simulation state.

use crate::engine::HandChoice;
use crate::cards::{CardId, Element};
use crate::ecs::world::Player;
use crate::effects::ScriptRegistry;
use crate::engine::{Action, CastSource, CastTarget, DeckChoice, PullApartSource, ResponseTarget, DamageOrigin, Activation, ChoicePurpose, TopCast};
use crate::grid::{Border, CardinalDirection, Loc, NUM_SQUARES};
use crate::state::{GameFormat, GameState, HandBacks, KnownDeckEnds, Mutation, Phase, PlayerId};
use crate::unit_magic::{MagicRequest, PreparedMagic};

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
/// Detached facts for one viewer. For a host request also read [crate::session::Decision::special_choices].
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Observation {
    /// Authenticated recipient of this projection.
    pub viewer: Player,
    /// Only the controller may see the other seat's otherwise private projection.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub controlled: Option<Box<Observation>>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    /// Resource owner while control is transferred. Opening decisions use the decision seat.
    pub acting_seat: Option<Player>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "is_zero"))]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<_>"))]
    /// Bit mask of seats whose next turn is controlled by their opponent.
    pub pending_control: u8,
    /// Rules format selected at setup.
    pub format: GameFormat,
    /// Turn number, starting at zero for the opening.
    pub turn: u16,
    /// Current phase. An outstanding response can suspend a turn.
    pub phase: Phase,
    /// Owner of the current turn. Query the session for eligible viewers.
    pub active_player: Player,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<_>"))]
    /// Public casting restrictions paired with affected seats.
    pub prohibited_spells: Vec<(Player, CardId)>,
    /// Winning seat when declared. Check the phase to distinguish a draw from ongoing play.
    pub winner: Option<Player>,
    /// Seat summaries indexed by player number.
    pub players: [Seat; 2],
    /// Site information indexed by square with hidden trap identities redacted.
    pub sites: [Option<Site>; NUM_SQUARES],
    /// Visible units. Use IDs for references across observations.
    pub units: Vec<Unit>,
    /// Visible artifacts with live IDs independent of row position.
    pub artifacts: Vec<Artifact>,
    /// Aura identities and their affected square masks.
    pub auras: Vec<Aura>,
    /// Face-down cards with no back. They only take up space.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<_>"))]
    pub flipped_cards: Vec<FlippedCard>,
    /// The viewer's hand in action-index order.
    pub hand: Vec<CardId>,
    /// The viewer's collection in action-index order.
    pub collection: Vec<CardId>,
    /// Spell identities known through controlled Imps.
    pub stolen_spells: Vec<StolenSpells>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<_>"))]
    /// Private spell sources accessible to the viewer.
    pub private_spells: Vec<PrivateSpells>,
    /// Direct replies. Preserve list order for [crate::session::Choice::Visible].
    pub visible_choices: Vec<Action>,
    /// Meaning of a shared choice when its rule supplies one. Only visible to the chooser.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub choice_purpose: Option<ChoicePurpose>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    /// Available copy candidates during an Archimago decision.
    pub magic_copies: Option<[CardId; crate::generated_rule_permissions::COPY_OFFERINGS]>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    /// The pending random spell once its identity has been revealed.
    pub pending_random_spell: Option<CardId>,
    #[cfg_attr(feature="serde",serde(skip_serializing_if="Vec::is_empty"))]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<_>"))]
    /// Spells currently revealed to both seats.
    pub revealed_spells: Vec<CardId>,
    /// Declared spells awaiting cast reactions on the shared Storyline.
    /// Pairs are (controller, spell), ordered from outermost to innermost.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<_>"))]
    pub pending_casts: Vec<(Player, CardId)>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<_>"))]
    /// Projected Pith casts. Preserve order for [crate::session::Choice::Stolen].
    pub stolen_choices: Vec<StolenCastChoice>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    /// Visible impacts and targets for a pending projectile.
    pub projectile: Option<ProjectileChoice>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    /// Current damage redirection prompt and incoming amount.
    pub damage_redirect: Option<DamageRedirectChoice>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    /// Random alternatives the viewer is permitted to resolve.
    pub random: Option<RandomDecision>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    /// Remembered information about the ends of the viewer's atlas.
    pub known_atlas: Option<KnownDeckEnds>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    /// Remembered information about the ends of the viewer's spellbook.
    pub known_spellbook: Option<KnownDeckEnds>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    /// Cards made available by a current look effect.
    pub looked_deck: Option<LookedDeck>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    /// The collection that a current effect lets the viewer look at without taking from it.
    pub looked_collection: Option<LookedCollection>,
    /// The offered unit targets select an allied Spellcaster to put to sleep.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<_>"))]
    pub choosing_sleeper: bool,
}

/// A card in the realm that lies face down with nothing on its back. Nothing but its place matters.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct FlippedCard {
    pub card: crate::cards::CardId,
    pub owner: crate::state::PlayerId,
    pub at: Loc,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct LookedDeck {
    pub source: CardId,
    pub deck: DeckChoice,
    pub bottom_first: bool,
    pub cards: Vec<CardId>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct LookedCollection {
    pub source: CardId,
    pub owner: Player,
    pub cards: Vec<CardId>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct RandomDecision {
    pub source: CardId,
    pub controller: Player,
    pub options: Vec<RandomOption>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct RandomOption {
    pub action: Action,
    pub selection: RandomSelection,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum RandomSelection {
    /// The public face on a die. Lucky rolls may offer a subset of its faces.
    DieFace { face: u8, sides: u8 },
    /// A spell in the viewer's own hand, including sites in the index.
    OwnSpell { hand_idx: u16 },
    /// Index among eligible opposing spells. No card identity or hand slot is revealed.
    BlindSpell { ordinal: u16 },
    OwnDiscard {
        hand_idx: u16,
    },
    DiscardKind {
        site: bool,
    },
    Unit {
        id: u16,
    },
    Artifact {
        id: u16,
    },
    Spell {
        card: CardId,
    },
    Site {
        sq: u8,
    },
    Square {
        sq: u8,
    },
    Mutation {
        mutation: Mutation,
    },
    Cemetery {
        owner: Player,
        index: usize,
        card: CardId,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct StolenCastChoice {
    pub imp: u16,
    /// Position among copies of this card held by this Imp.
    pub occurrence: usize,
    pub card: CardId,
    pub cast: StolenCast,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub enum StolenCast {
    Response(ResponseTarget),
    Declared(CastTarget),
    DeclaredFrom { origin: Loc, target: CastTarget },
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct ProjectileChoice {
    /// First impact options in `CardinalDirection::ALL` order.
    pub first_impacts: Option<[Vec<u16>; 4]>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<_>"))]
    pub trap_impacts: Vec<(Action, Vec<u16>)>,
    pub damage_target: Option<u16>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct DamageRedirectChoice {
    pub chooser: Player,
    pub recipient: u16,
    pub amount: i16,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Seat {
    pub avatar_id: u16,
    /// Public setup marks for discounted minion casts, one bit per realm square.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "no_squares"))]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<_>"))]
    pub marked_cast_squares: u32,
    /// This seat's public, set-aside rules reference, visible to both players.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub reference: Option<CardId>,
    pub kept_hand: bool,
    pub mana: u16,
    pub atlas_count: usize,
    pub spellbook_count: usize,
    pub hand_count: usize,
    /// The backs of the entire hand are public, including cards with known faces.
    pub hand_backs: HandBacks,
    pub collection_count: usize,
    pub cemetery: Vec<CardId>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<_>"))]
    pub plundered_cemetery: Vec<usize>,
    pub banished_count: usize,
    /// The banished zone remains public after the event that moved a card there.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Vec::is_empty"))]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<_>"))]
    pub banished: Vec<CardId>,
    /// Faces this viewer knows, including private looks at an opponent's hand.
    /// Use `public_hands` when the audience includes both seats.
    pub revealed_hand: Vec<CardId>,
    /// Minimum counts remembered from anonymous reveals, excluding known faces.
    pub revealed_hand_backs: HandBacks,
    pub revealed_atlas_top: Option<CardId>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub revealed_spellbook_top: Option<CardId>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Site {
    pub card: CardId,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<_>"))]
    pub face_down: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub known_trap: Option<CardId>,
    pub owner: Player,
    pub controller: Player,
    pub is_rubble: bool,
    pub has_flood_marker: bool,
    pub tapped: bool,
    pub ward: bool,
    pub vault_claimed: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<_>"))]
    pub successfully_attacked: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub chosen_affinity: Option<Element>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Unit {
    pub id: u16,
    pub card: CardId,
    pub owner: Player,
    pub controller: Player,
    pub location: Loc,
    /// The footprint of a unit whose actions use an anchor.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub occupied: Option<Vec<Loc>>,
    pub life: Option<i16>,
    pub damage: i16,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<_>"))]
    pub copied_token: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub twin_of: Option<u16>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub inherited: Option<(u16, CardId)>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<_>"))]
    pub flipped: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub faith_grants: Option<[u16; 2]>,
    pub deaths_door: bool,
    /// Arrival turn while at Death's Door. A death blow needs a later turn.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub deaths_door_since: Option<u16>,
    pub tapped: bool,
    pub ward: bool,
    pub stealth: bool,
    pub silenced: bool,
    pub disabled: bool,
    pub carried_by: Option<u16>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub cage: Option<u16>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub mutation: Option<Mutation>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Artifact {
    pub id: u16,
    pub card: CardId,
    pub owner: Player,
    pub controller: Player,
    pub location: Loc,
    pub carried_by: Option<u16>,
    pub tapped: bool,
    pub facing: u8,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<_>"))]
    pub copied_token: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub counters: Option<u8>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct Aura {
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<_>"))]
    pub tapped: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub animation: Option<u8>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub copied_from: Option<CardId>,
    pub id: u16,
    pub card: CardId,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "std::ops::Not::not"))]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<_>"))]
    pub copied_token: bool,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub owner: Option<Player>,
    pub controller: Player,
    pub squares: u32,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub turn_counters: Option<u8>,
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub border: Option<Border>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct StolenSpells {
    pub imp: u16,
    pub cards: Vec<CardId>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
pub struct PrivateSpells {
    pub caster: u16,
    pub cards: Vec<CardId>,
}

#[cfg(feature = "serde")]
fn is_zero(mask: &u8) -> bool { *mask == 0 }

#[cfg(feature = "serde")]
fn no_squares(mask: &u32) -> bool { *mask == 0 }

/// Project the realm and currently supported player-visible decisions.
/// A caller interpreting actions outside these decision families still
/// needs the private game resolver.
pub fn observe(state: &GameState, viewer: Player, registry: &impl ScriptRegistry) -> Observation {
    let offers = state.policy_actions_with(viewer, registry);
    from_offers(state, viewer, &offers)
}

/// Project the audited offers used by an observation-only player policy.
/// Includes ordinary board actions and keeps unread Atlas placement choices private.
pub fn observe_for_policy(
    state: &GameState,
    viewer: Player,
    registry: &impl ScriptRegistry,
) -> Observation {
    let offers = state.policy_actions_with(viewer, registry);
    policy_from_offers(state, viewer, registry, offers, None)
}

pub(crate) fn policy_from_offers(
    state: &GameState, viewer: Player, registry: &impl ScriptRegistry, offers: Vec<Action>,
    stolen_replies: Option<&mut Vec<Action>>,
) -> Observation {
    let mut result = if state.turn_controlled && state.action_player() == u8::from(viewer)
        && state.action_seat() == state.active_player
    {
        let actor = state.active_player.try_into().unwrap();
        let controlled = policy_for_seat(state, actor, registry, offers, stolen_replies);
        let mut result = policy_for_seat(state, viewer, registry, vec![], None);
        result.visible_choices = controlled.visible_choices.clone();
        result.choice_purpose = controlled.choice_purpose;
        result.stolen_choices = controlled.stolen_choices.clone();
        result.random = controlled.random.clone();
        result.projectile = controlled.projectile.clone();
        result.controlled = Some(Box::new(controlled));
        result
    } else {
        policy_for_seat(state, viewer, registry, offers, stolen_replies)
    };
    if result.controlled.is_none() && state.turn_controlled && state.action_player() == u8::from(viewer) {
        let seat = state.active_player.try_into().unwrap();
        result.controlled = Some(Box::new(policy_for_seat(state, seat, registry, vec![], None)));
    }
    result
}

fn add_controlled_view(state: &GameState, view: &mut Observation) {
    if state.turn_controlled && state.action_player() == u8::from(view.viewer) {
        view.controlled = Some(Box::new(project(state, state.active_player.try_into().unwrap(), vec![])));
    }
}

// A policy view requires an exact square even when a direct submission
// may omit it for a single unit. Reuse the caster's legal domain.
fn visible_magic_target(state: &GameState, card: CardId, request: &MagicRequest) -> bool {
    if request.target_unit.is_none() && request.target_sq.is_none() {
        return true;
    }
    let spec = crate::catalog::magic::target_spec(card);
    if spec.needs_explicit_choices() {
        return true;
    }
    let Some(index) = state.unit_index(request.caster_id) else { return false };
    let mut visible = false;
    crate::actions::magic_targets_at_origin(state, &state.units[index], card, |sq, unit| {
        visible |= (sq, unit) == (request.target_sq, request.target_unit);
    });
    visible
}

fn policy_for_seat(
    state: &GameState, viewer: Player, registry: &impl ScriptRegistry, offers: Vec<Action>,
    stolen_replies: Option<&mut Vec<Action>>,
) -> Observation {
    let player = PlayerId::from(viewer);
    use crate::ecs::interrupt::{CatalogRoute, Window};
    let window = Window::pending(state);
    let random = project_random_decision(state, player, &offers);
    let root = !state.has_pending_response();
    let main = root && state.phase == Phase::Main;
    let opening = root && state.phase == Phase::Start && state.turn == 1;
    let seat = &state.players[usize::from(player)];
    let blind_pathfinder = opening
        && !seat.atlas.is_empty()
        && seat.revealed_atlas_top().is_none()
        && state
            .avatar_of(player)
            .is_some_and(|avatar| avatar.card.plays_only_from_atlas());
    // Only a live stolen spell can produce a choice. Sort the private action
    // with its projection so the two lists share the exact same indices.
    let stolen_choices = if state.pith_spells.is_empty() || offers.is_empty() {
        Vec::new()
    } else {
        let mut pairs: Vec<_> = offers.iter().filter_map(|&action| {
            project_stolen_cast(state, player, action, registry).map(|choice| (choice, action))
        }).collect();
        pairs.sort_by_key(|(choice, _)| (choice.imp, choice.card.0, choice.occurrence));
        if let Some(replies) = stolen_replies {
            replies.extend(pairs.iter().map(|&(_, action)| action));
        }
        pairs.into_iter().map(|(choice, _)| choice).collect()
    };
    let mut visible_choices: Vec<_> = offers
        .into_iter()
        .filter(|action| match action {
            Action::DrawChoice { .. } => !blind_pathfinder,
            Action::AvatarPlaySite { hand_idx, sq } => {
                main || (opening
                    && state.avatar_of(player).is_some_and(|avatar| {
                        crate::sites::play::validate_hand_site(state, player, avatar, *hand_idx, *sq)
                            .is_ok()
                    }))
            }
            Action::CastMagic {
                hand_idx,
                caster_id,
                ..
            }
            | Action::CastMagicWithX {
                hand_idx,
                caster_id,
                ..
            } => {
                main && seat.hand.get(usize::from(*hand_idx)).is_some_and(|&physical| {
                    let card = crate::catalog::equipment_rules::hand_spell(state, player, physical);
                    let request = MagicRequest::from_action(*caster_id, *action);
                    if !visible_magic_target(state, card, &request) {
                        return false;
                    }
                    PreparedMagic::new(state, player, card, request)
                        .and_then(|cast| cast.check_dispel(state, player, registry).map_err(Into::into))
                        .is_ok()
                })
            }
            Action::ChooseMoveAttack {
                attacker_id,
                target,
            } => crate::combat::validate_move_attack(state, player, *attacker_id, *target).is_ok(),
            // These combat responses use public fighters or choices in the current battle.
            Action::Intercept { .. }
            | Action::TapForReveal { .. } | Action::HideArtifact { .. } | Action::SummonRevealed { .. } | Action::BanishRevealed { .. } | Action::BottomRevealed { .. } | Action::CastFree { .. } | Action::FinishSelection
            | Action::Stitch { .. } | Action::DamagePart { .. }
            | Action::DefendWithSite | Action::StrikeDefendingSite
            | Action::ChooseDefender { .. }
            | Action::Defend { .. }
            | Action::StayInFight { .. }
            | Action::AllocateDamage { .. } => true,
            Action::PassAttackResponses
            | Action::PassDefenseResponses
            | Action::CastResponse { source: CastSource::Hand(_) | CastSource::Private(_) | CastSource::SpellbookTop(TopCast::Card(_)), .. }
            | Action::Evade { .. } => true,
            Action::Teleport { .. }
            | Action::TeleportFootprint { .. }
            | Action::ChooseDirection { .. }
            | Action::ChooseMovement { .. }
            | Action::ChooseTrapProjectile { .. }
            | Action::ChooseProjectileHit { .. }
            | Action::ChoosePower { .. }
            | Action::ChooseWard { .. }
            | Action::ChooseDamage { .. }
            | Action::BoostSiteDamage { .. }
            | Action::ChooseDamagePrevention { .. }
            | Action::ChooseDamageRedirect { .. }
            | Action::ChooseDamageModifier { .. } => true,
            Action::SearchSpellbook
            | Action::ChooseFoundCard { .. }
            | Action::ChooseCard { .. }
            | Action::ChooseSacrifice { .. }
            | Action::ChoosePayment { .. }
            | Action::RaiseMinion { .. }
            | Action::ChooseUnitStep { .. }
            | Action::ChooseUnit { .. }
            | Action::ChooseSquare { .. }
            | Action::ChooseEntityAt { .. }
            | Action::ChooseSites { .. }
            | Action::ChooseFacing { .. }
            | Action::ChooseEntity { .. }
            | Action::ChooseArtifact { .. }
            | Action::ChooseDestination { .. }
            | Action::ChooseDeckOrder { .. }
            | Action::ChooseLookedDeckCard { .. }
            | Action::ChooseSacrificeType { .. }
            | Action::ChooseWake { .. }
            | Action::Pursue { .. } | Action::OrderPursuit { .. }
            | Action::PathShot { .. }
            | Action::ChoosePlayer { .. }
            | Action::ChooseCemeteryCard { .. }
            | Action::CastBuriedMagic { .. } | Action::DeclineBuriedMagic
            | Action::CastCopiedMagic { .. }
            | Action::ChooseCaster { .. }
            | Action::ChooseCast { .. }
            | Action::ChooseOptional { .. }
            | Action::ChoosePlacement { .. }
            | Action::ChooseDrag { .. }
            | Action::OrderStartTrigger { .. }
            | Action::OrderStartSiteTrigger { .. }
            | Action::OrderStartArtifactTrigger { .. }
            | Action::OrderStartAuraTrigger { .. }
            | Action::OrderStartTargetedTrigger { .. }
            | Action::OrderCastReaction { .. }
            | Action::OrderCastSiteReaction { .. }
            | Action::ChooseTarget { .. }
            | Action::OrderSummonSite { .. }
            | Action::OrderSummonAura { .. }
            | Action::OrderWallCrossing { .. }
            | Action::OrderAttackedSite { .. }
            | Action::OrderAttackedSiteAura { .. }
            | Action::OrderGenesis { .. }
            | Action::OrderEntryKeyword { .. }
            | Action::OrderGrantedGenesis { .. }
            | Action::OrderEndTrigger { .. }
            | Action::OrderEndSiteTrigger { .. }
            | Action::ChooseBearer { .. }
            | Action::ChooseHandCard { .. } => true,
            Action::ChooseCost { .. } => matches!(window, Some(Window::CastDeclaration)),
            Action::ChooseUnitEffect { .. } => matches!(window, Some(Window::Catalog(CatalogRoute::MinionTriggers))),
            Action::ChooseRandomOutcome { .. } | Action::ChooseRandomDiscardKind { .. } => {
                // Projection succeeds only when every offered action has a safe description.
                random.is_some()
            }
            // The collection prompt offers only its reserved spell. Its private
            // index is relative to the bearer, just like the viewer's spell list.
            Action::CastSpell { source: CastSource::Private(index), caster_id, .. }
            | Action::CastSpellFrom { source: CastSource::Private(index), caster_id, .. }
                if matches!(window, Some(Window::Catalog(CatalogRoute::CollectionAccess))) => {
                    state.unit_index(*caster_id).is_some_and(|i| state.units[i].controller == player)
                        && crate::casting::permanent::private_spells(state, *caster_id)
                            .nth(*index)
                            .is_some_and(|(_, spell)| crate::catalog::collection_access::collection_grant(
                                state, *caster_id, Some(spell.card),
                            ))
                }
            Action::CastSpell { source: CastSource::Collection(_), .. } => matches!(window, Some(Window::Collection)),
            Action::CastSpell { source: CastSource::Stolen(_), .. }
            | Action::CastSpellFrom { source: CastSource::Stolen(_), .. } => false,
            Action::SpringTrap { .. }
            | Action::SpringTrapAt { .. }
            | Action::SpringTrapAlong { .. }
            | Action::SpringDirectionalTrap { .. }
            | Action::DeclineTrapReactivation => main || state.trap_reactivation.is_some(),
            // Every additional activation must declare its audience. The
            // resource seat owns the hand, cemetery and collection operands.
            Action::ActivateAbility { ability, .. } => match ability {
                Activation::RevealAtlas | Activation::PlayAtlas { .. } | Activation::PlayAtlasInRift { .. } => {
                    (main || opening) && seat.revealed_atlas_top().is_some()
                }
                Activation::TransformFromHand { .. }
                | Activation::BanishFromCemetery { .. }
                | Activation::BanishAt { .. }
                | Activation::Discard { .. }
                | Activation::WithUnit { .. }
                | Activation::UnitAt { .. }
                | Activation::LaunchAt { .. }
                | Activation::StorePower { .. }
                | Activation::SpendPower(_)
                | Activation::TapForRoll { .. }
                | Activation::LaunchProjectile
                | Activation::SacrificeToSummon { .. }
                | Activation::SummonCompanion
                | Activation::StealArtifact { .. }
                | Activation::ThrowUnit { .. }
                | Activation::PullUnit { .. }
                | Activation::CopyDeadMinion { .. }
                | Activation::DiscardForControl { .. }
                | Activation::BorrowSetAside
                | Activation::BanishForAbilities { .. }
                | Activation::DigestSite
                | Activation::StartFight
                | Activation::TapForMana
                | Activation::DiscardAt { .. }
                | Activation::SwapSites { .. }
                | Activation::Printed { .. }
                | Activation::Search
                | Activation::PlayOrDrawSite
                | Activation::Push { .. }
                | Activation::ApplyPenalty { .. }
                | Activation::FreeCaptive { .. }
                | Activation::BreakStealth
                | Activation::Aim(_)
                | Activation::ThrowArtifact { .. } => main,
            },
            // Blind atlas offers depend on the unread top card, including whether
            // a reveal is offered. Only expose placement after disclosure.
            Action::AvatarPlayAtlasSite { .. }
            | Action::PlaySiteCopy { hand_idx: None, .. }
            | Action::PullApart { source: PullApartSource::Site { hand_idx: None, .. }, .. } =>
                (main || opening) && seat.revealed_atlas_top().is_some(),
            Action::PlaySiteCopy { hand_idx: Some(_), .. }
            | Action::PullApart { source: PullApartSource::Site { hand_idx: Some(_), .. }, .. } => main || opening,
            Action::ShootRanged { .. }
            | Action::FloodAndTeleport { .. }
            | Action::ActivateSite { .. }
            | Action::MoveAndAttack { .. }
            | Action::PickUp { .. }
            | Action::Drop { .. }
            | Action::CopyFromCemetery { .. }
            | Action::PullApart { source: PullApartSource::Avatar, .. }
            | Action::AvatarDrawSite
            | Action::PlayCollectionSite { .. }
            | Action::CastSpell { .. }
            | Action::CastSpellFrom { .. }
            | Action::TransformSite { .. }
            | Action::SummonEvil { .. }
            | Action::CastMinion { .. }
            | Action::CastMinionWithCaster { .. }
            | Action::CastCemeteryMinion { .. }
            | Action::CastCemeteryMagic { .. }
            | Action::CastByBanishment { .. }
            | Action::Constrict { .. }
            | Action::SiteAttack { .. }
            | Action::ClaimTreasure { .. }
            | Action::CastSiteMagic { .. }
            | Action::CastPlunderedSiteMagic { .. }
            | Action::CastArtifact { .. }
            | Action::CastFacingArtifact { .. }
            | Action::CastCarriedArtifact { .. }
            | Action::CastAura { .. }
            | Action::CastBorderAura { .. }
            | Action::MoveUnit { .. }
            | Action::AttackSite { .. }
            | Action::EndTurn => main,
            Action::AttackUnit { .. } | Action::AttackUnitAt { .. } => {
                main || window == Some(Window::Catalog(CatalogRoute::BorrowedAbilities))
            }
            Action::MoveByPath { attack: None, .. } => main || matches!(window,
                Some(Window::Combat | Window::Catalog(CatalogRoute::MinionFlights | CatalogRoute::BorrowedAbilities | CatalogRoute::IdentityControl | CatalogRoute::SiteTrigger))),
            // The session lists grouped cargo as special choices.
            Action::PickUpCargo { .. } | Action::DropCargo { .. }
            | Action::MoveByPath { .. } | Action::CastResponse { .. } => false,
            Action::KeepHand
            | Action::Mulligan { .. }
            | Action::DeclareDrawSplit { .. }
            | Action::OrderDrawTrigger { .. }
            | Action::ChooseSiteAffinity { .. }
            | Action::OrderSiteGenesis { .. }
            | Action::ChooseSiteGenesisTarget { .. }
            | Action::ChooseSiteGenesisToken { .. }
            | Action::ChooseGenesisTarget { .. }
            | Action::ChooseDeck { .. }
            | Action::ChooseBottom { .. }
            | Action::ChooseArtifactPayment { .. }
            | Action::OrderDeathrite { .. }
            | Action::ChooseKillDraw { .. }
            | Action::OrderKillTrigger { .. }
            | Action::OrderArtifactDeathTrigger { .. }
            | Action::OrderSiteDeathTrigger { .. }
            | Action::OrderPassiveEntry { .. }
            | Action::AnimateAura { .. }
            | Action::PlaceAuraCopy { .. }
            | Action::PlaceOversized { .. }
            | Action::ChooseStepOrigin { .. }
            | Action::ShrinkAvatar { .. }
            | Action::ChooseProjectileOrigin { .. }
            | Action::ChooseStep { .. }
            | Action::RespondToRip { .. }
            | Action::DrawFromCollection { .. }
            | Action::DeclineCollectionCast => true,
        })
        .collect();
    if matches!(
        visible_choices.first(),
        Some(Action::ChooseCard { .. })
    ) {
        // The search grants access to eligible identities. A present card's
        // first occurrence in the unread pile has no role in the choice.
        visible_choices.sort_by_key(|action| match action {
            Action::ChooseCard { card: Some(card) } => u32::from(card.0),
            _ => u32::MAX,
        });
    }
    let mut observation = project(state, viewer, visible_choices);
    observation.random = random;
    observation.stolen_choices = stolen_choices;
    // Hidden removals can reorder the shared storage. The live view orders
    // each Imp's known cards by catalog identity instead.
    for spells in &mut observation.stolen_spells {
        spells.cards.sort_by_key(|card| card.0);
    }
    if let (Some(action), Some(projectile)) =
        (observation.visible_choices.first(), &state.projectile)
    {
        observation.projectile = match action {
            Action::ChooseDirection { .. }
                if crate::ecs::interrupt::Window::pending(state) == Some(crate::ecs::interrupt::Window::Projectile) => {
                let first_impacts = CardinalDirection::ALL
                    .map(|direction| projectile.first_impact(state, direction, None).to_vec());
                Some(ProjectileChoice {
                    first_impacts: Some(first_impacts),
                    trap_impacts: Vec::new(),
                    damage_target: None,
                })
            }
            Action::ChooseTrapProjectile { .. } => Some(ProjectileChoice {
                first_impacts: None,
                trap_impacts: observation.visible_choices.iter().filter_map(|&choice| {
                    let Action::ChooseTrapProjectile { direction, region } = choice else {
                        return None;
                    };
                    Some((choice, projectile.first_impact(state, direction, Some(region)).to_vec()))
                }).collect(),
                damage_target: None,
            }),
            Action::ChooseDamage { origin: DamageOrigin::Projectile, .. } | Action::ChooseDamagePrevention { .. } => Some(ProjectileChoice {
                first_impacts: None,
                trap_impacts: Vec::new(),
                damage_target: projectile.pending_damage_target(),
            }),
            _ => None,
        };
    }
    observation
}

fn die_face(faces: &[u16], outcome: u16) -> Option<RandomSelection> {
    let face = u8::try_from(outcome).ok()?;
    let sides = u8::try_from(faces.len()).ok()?;
    (1..=sides).contains(&face).then_some(RandomSelection::DieFace { face, sides })
}

fn project_random_decision(
    state: &GameState,
    player: PlayerId,
    offers: &[Action],
) -> Option<RandomDecision> {
    if !matches!(
        offers.first(),
        Some(Action::ChooseRandomOutcome { .. } | Action::ChooseRandomDiscardKind { .. })
    ) {
        return None;
    }
    use crate::random::{Continuation, EffectOutcome};
    let pending = crate::random::pending(state)?;
    if pending.chooser() != player {
        return None;
    }
    let continuation = pending.continuation();
    // The controller who may affect the cards can differ from the player
    // choosing the outcome. Preserve physical indices for duplicate copies.
    let candidates: Vec<_> = match continuation {
        Continuation::Raise(ctx) => crate::cemetery::dead_minions(state, ctx.controller).collect(),
        _ => Vec::new(),
    };
    let own_spells: Vec<_> = match continuation {
        Continuation::Pith(ctx) if crate::catalog::pith_imp::owner_of_hand(ctx) == player => {
            crate::catalog::pith_imp::spell_slots(state, player).collect()
        }
        _ => Vec::new(),
    };
    // Resolve the domain exhaustively. A new continuation must specify exactly
    // what its chooser may see. Never shorten or reorder a decision silently.
    let options: Vec<_> = offers.iter().copied().map(|action| {
        use crate::random::RandomChoice;
        let selection = match RandomChoice::parse(action)? {
            RandomChoice::DiscardKind(site) => {
                if continuation.discard_victim()? == player {
                    return None;
                }
                RandomSelection::DiscardKind { site }
            }
            RandomChoice::Outcome(outcome) => match continuation {
                Continuation::Jester { .. }
                | Continuation::Pookas(_)
                | Continuation::StrikeDiscard { .. }
                | Continuation::CostDiscard { .. }
                | Continuation::Effect { outcome: EffectOutcome::Discard { .. }, .. } => {
                    if continuation.discard_victim()? != player {
                        return None;
                    }
                    RandomSelection::OwnDiscard { hand_idx: outcome }
                }
                Continuation::Salmon(_) => die_face(&crate::random::D20, outcome)?,
                Continuation::CatalogD6(_) => die_face(&crate::random::D6, outcome)?,
                Continuation::Pith(ctx) => {
                    if crate::catalog::pith_imp::owner_of_hand(ctx) == player {
                        let index = *own_spells.get(usize::from(outcome))?;
                        RandomSelection::OwnSpell { hand_idx: u16::try_from(index).ok()? }
                    } else {
                        RandomSelection::BlindSpell { ordinal: outcome }
                    }
                }
                Continuation::Chaoswish { .. } => RandomSelection::Spell { card: CardId(outcome) },
                Continuation::DamageUnit { .. } | Continuation::Hunt(_) => RandomSelection::Unit { id: outcome },
                Continuation::TeleportSource(_)
                | Continuation::TeleportArtifact { .. }
                | Continuation::Landing { .. } => RandomSelection::Square {
                    sq: u8::try_from(outcome).ok()?,
                },
                Continuation::MutateSource(_) => RandomSelection::Mutation {
                    mutation: *Mutation::OPTIONS.get(usize::from(outcome))?,
                },
                Continuation::Effect { outcome: EffectOutcome::Artifact, .. } => {
                    RandomSelection::Artifact { id: outcome }
                }
                Continuation::Effect { outcome: EffectOutcome::Site, .. } => {
                    RandomSelection::Site { sq: u8::try_from(outcome).ok()? }
                }
                Continuation::Raise(_) => {
                    let &(source, card) = candidates.get(usize::from(outcome))?;
                    RandomSelection::Cemetery { owner: Player::seated(source.owner), index: source.index, card }
                }
            },
        };
        Some(RandomOption { action, selection })
    }).collect::<Option<_>>()?;
    (!options.is_empty()).then(|| RandomDecision {
        source: pending.source(),
        controller: Player::seated(continuation.ctx().controller),
        options,
    })
}

/// Resolve a visible stolen-spell choice against the viewer's current offers.
/// The trusted host can submit the returned action to the engine.
pub fn resolve_stolen_cast(
    state: &GameState,
    viewer: Player,
    choice: StolenCastChoice,
    registry: &impl ScriptRegistry,
) -> Option<Action> {
    let player = PlayerId::from(viewer);
    let seat = if state.turn_controlled { state.action_seat() } else { player };
    state.policy_offers(player, registry)
        .into_iter()
        .find(|&action| project_stolen_cast(state, seat, action, registry) == Some(choice))
}

fn project_stolen_cast(
    state: &GameState,
    player: PlayerId,
    action: Action,
    registry: &impl ScriptRegistry,
) -> Option<StolenCastChoice> {
    let (slot, imp, cast) = match action {
        Action::CastSpell { source: CastSource::Stolen(slot), caster_id, target } => {
            (slot, caster_id, StolenCast::Declared(target))
        }
        Action::CastSpellFrom { source: CastSource::Stolen(slot), caster_id, origin, target } => {
            (slot, caster_id, StolenCast::DeclaredFrom { origin, target })
        }
        Action::CastResponse { source: CastSource::Stolen(slot), caster_id, target } =>
            (slot, caster_id, StolenCast::Response(target)),
        _ => return None,
    };
    let spell = state.pith_spells.get(slot)?;
    if spell.imp != imp
        || !state
            .unit_index(imp)
            .is_some_and(|index| state.units[index].controller == player)
    {
        return None;
    }
    if let StolenCast::Declared(target) = cast
        && let Some(request) = MagicRequest::from_cast_target(imp, target)
    {
        if !visible_magic_target(state, spell.card, &request) {
            return None;
        }
        PreparedMagic::new(state, player, spell.card, request)
            .and_then(|cast| cast.check_dispel(state, spell.owner, registry).map_err(Into::into))
            .ok()?;
    }
    let occurrence = state.pith_spells[..slot]
        .iter()
        .filter(|other| other.imp == imp && other.card == spell.card)
        .count();
    Some(StolenCastChoice {
        imp,
        occurrence,
        card: spell.card,
        cast,
    })
}

pub(crate) fn from_offers(state: &GameState, viewer: Player, offers: &[Action]) -> Observation {
    let window = crate::ecs::interrupt::Window::pending(state);
    let choices = offers
        .iter()
        .copied()
        .filter(|action| {
            recorded_prompt(window, *action)
                || (state.trap_reactivation.is_some() && matches!(action,
                    Action::SpringTrap { .. } | Action::SpringTrapAt { .. }
                    | Action::SpringTrapAlong { .. } | Action::SpringDirectionalTrap { .. }
                    | Action::DeclineTrapReactivation))
        })
        .collect();
    let mut view = project(state, viewer, choices);
    add_controlled_view(state, &mut view);
    view
}

fn recorded_prompt(window: Option<crate::ecs::interrupt::Window>, action: Action) -> bool {
    use crate::ecs::interrupt::Window;
    // Reusing an operand must never opt another decision into the recorded view.
    // The policy projection audits its interactive offers separately.
    match action {
        Action::DrawChoice { .. } => return !matches!(window, Some(Window::Blink)),
        Action::ChooseMovement { .. } | Action::ChooseDirection { .. } | Action::ChooseWard { .. } => {
            return window == Some(Window::Recipient);
        }
        Action::ChooseSquare { .. } => return !matches!(window, None | Some(Window::AuraExpiry)),
        Action::ChoosePlacement { .. } => return matches!(
            window,
            Some(Window::Overflow | Window::Replication | Window::CagePlacement | Window::Maelstrom)
        ),
        Action::ChooseHandCard { choice } => return window == Some(Window::SiteAttack)
            || (window == Some(Window::Catalog(crate::ecs::interrupt::CatalogRoute::MinionTriggers))
                && choice == HandChoice::DeclineDiscard),
        Action::ChooseUnit { .. } => return window != Some(Window::Flood),
        Action::ChooseEntityAt { .. } => return matches!(window, Some(Window::Detonation | Window::Projectile | Window::Recipient
            | Window::Catalog(crate::ecs::interrupt::CatalogRoute::DamageAllocation))),
        Action::TeleportFootprint { .. } => return window == Some(Window::Catalog(
            crate::ecs::interrupt::CatalogRoute::DamageAllocation,
        )),
        Action::ChooseStep { .. } => return matches!(window, Some(Window::Projectile | Window::RouteDeclaration)),
        Action::ChooseDestination { .. } => return matches!(window, Some(Window::Transform | Window::Catalog(_))),
        _ => {}
    }
    matches!(
        action,
        Action::KeepHand
            | Action::Mulligan { .. }
            | Action::DeclareDrawSplit { .. }
            | Action::OrderDrawTrigger { .. }
            | Action::ChooseSiteAffinity { .. }
            | Action::OrderSiteGenesis { .. }
            | Action::ChooseSiteGenesisTarget { .. }
            | Action::ChooseSiteGenesisToken { .. }
            | Action::ChooseGenesisTarget { .. }
            | Action::ChooseDeckOrder { .. }
            | Action::ChooseLookedDeckCard { .. }
            | Action::ChooseSacrificeType { .. }
            | Action::ChooseWake { .. }
            | Action::BoostSiteDamage { .. }
            | Action::ChooseDamagePrevention { .. }
            | Action::TapForReveal { .. } | Action::HideArtifact { .. } | Action::SummonRevealed { .. } | Action::BanishRevealed { .. } | Action::BottomRevealed { .. } | Action::CastFree { .. } | Action::FinishSelection
            | Action::Stitch { .. } | Action::DamagePart { .. }
            | Action::DefendWithSite | Action::StrikeDefendingSite
            | Action::PassDefenseResponses
            | Action::ChoosePayment { .. }
            | Action::CastResponse { source: CastSource::Hand(_) | CastSource::Private(_) | CastSource::SpellbookTop(TopCast::Card(_)), .. }
            | Action::Pursue { .. } | Action::OrderPursuit { .. }
            | Action::PathShot { .. }
            | Action::ChoosePlayer { .. }
            | Action::ChooseCemeteryCard { .. }
            | Action::CastBuriedMagic { .. } | Action::DeclineBuriedMagic
            | Action::CastCopiedMagic { .. }
            | Action::ChooseCaster { .. }
            | Action::ChooseCast { .. }
            | Action::ChooseOptional { .. }
            | Action::ChooseDeck { .. }
            | Action::ChooseBottom { .. }
            | Action::ChooseArtifactPayment { .. }
            | Action::ChooseEntity { .. }
            | Action::ChooseArtifact { .. }
            | Action::OrderDeathrite { .. }
            | Action::ChooseKillDraw { .. }
            | Action::OrderKillTrigger { .. }
            | Action::OrderArtifactDeathTrigger { .. }
            | Action::OrderSiteDeathTrigger { .. }
            | Action::OrderPassiveEntry { .. }
            | Action::OrderGenesis { .. }
            | Action::OrderEntryKeyword { .. }
            | Action::OrderGrantedGenesis { .. }
            | Action::OrderSummonSite { .. }
            | Action::OrderSummonAura { .. }
            | Action::OrderWallCrossing { .. }
            | Action::OrderAttackedSite { .. }
            | Action::OrderAttackedSiteAura { .. }
            | Action::OrderCastSiteReaction { .. }
            | Action::AnimateAura { .. }
            | Action::PlaceAuraCopy { .. }
            | Action::PlaceOversized { .. }
            | Action::ChooseStepOrigin { .. }
            | Action::ShrinkAvatar { .. }
            | Action::ChooseDrag { .. }
            | Action::ChooseDamage { origin: DamageOrigin::Unit(_), .. }
            | Action::ChooseProjectileOrigin { .. }
            | Action::RespondToRip { .. }
            | Action::DrawFromCollection { .. }
            | Action::CastSpell { source: CastSource::Collection(_), .. }
            | Action::DeclineCollectionCast
    )
}

fn project(state: &GameState, viewer: Player, visible_choices: Vec<Action>) -> Observation {
    let player = PlayerId::from(viewer);
    let seat = &state.players[usize::from(player)];
    let hands = crate::revelation::hand_visibility(state);
    let players = [0, 1].map(|id| {
        let seat = &state.players[usize::from(id)];
        let public = hands[usize::from(id)];
        let (faces, revealed_hand_backs) = if id != player && public.0.len() < seat.hand.len() {
            seat.private_hand_view().unwrap_or(public)
        } else {
            public
        };
        Seat {
            avatar_id: seat.avatar_unit_id,
            marked_cast_squares: state.harbinger_squares[usize::from(id)],
            reference: state.borrowed_abilities.set_aside[usize::from(id)],
            kept_hand: seat.kept_hand,
            mana: state.available_mana(id),
            atlas_count: seat.atlas.len(),
            spellbook_count: seat.spellbook.len(),
            hand_count: seat.hand.len(),
            hand_backs: state.hand_backs(id),
            collection_count: seat.collection.len(),
            cemetery: seat.cemetery.to_vec(),
            plundered_cemetery: seat.plundered_cemetery.clone(),
            banished_count: seat.banished.len(),
            banished: seat.banished.clone(),
            revealed_hand: faces.to_vec(),
            revealed_hand_backs,
            revealed_atlas_top: seat.revealed_atlas_top(),
            revealed_spellbook_top: seat.revealed_spellbook_top()
                .or_else(|| crate::casting::permanent::revealed_spellbook_top(state, id)),
        }
    });
    let sites = state.sites.map(|site| {
        site.map(|site| Site {
            card: site.card,
            face_down: site.face_down.is_some(),
            known_trap: site.face_down.filter(|_| {
                site.trap_revealed || site.owner == player || site.controller == player
            }),
            owner: Player::seated(site.owner),
            controller: Player::seated(site.controller),
            is_rubble: site.is_rubble,
            has_flood_marker: site.latest_flood().is_some(),
            tapped: site.tapped,
            ward: site.ward,
            vault_claimed: site.vault_claimed,
            successfully_attacked: site.successfully_attacked,
            chosen_affinity: site.chosen_affinity,
        })
    });
    let units = state
        .units
        .iter()
        .map(|unit| Unit {
            id: unit.id,
            card: unit.card,
            owner: Player::seated(unit.owner),
            controller: Player::seated(unit.controller),
            location: Loc {
                sq: unit.sq,
                region: unit.region,
            },
            occupied: unit.footprint.map(|_| crate::ecs::geometry::locations(state, unit).collect()),
            life: unit.is_avatar.then_some(unit.life),
            damage: unit.damage,
            copied_token: state.unit_is_copied_token(unit.id),
            twin_of: unit.twin_of.map(std::num::NonZeroU16::get),
            inherited: unit.inherited.map(|(id, card)| (id.get(), card)),
            flipped: unit.flipped,
            faith_grants: state.redirect_counts(unit.id),
            deaths_door: unit.deaths_door,
            deaths_door_since: unit.deaths_door.then_some(unit.door_turn),
            tapped: unit.tapped,
            ward: unit.ward,
            stealth: unit.stealth,
            silenced: unit.silenced,
            disabled: unit.is_disabled(),
            carried_by: unit.carried_by,
            cage: unit.cage(),
            mutation: unit.mutation,
        })
        .collect();
    let artifacts = state
        .artifacts
        .iter()
        .map(|artifact| Artifact {
            id: artifact.id,
            card: artifact.card,
            owner: Player::seated(artifact.owner),
            controller: Player::seated(state.artifact_controller(artifact).unwrap_or(artifact.controller)),
            location: Loc {
                sq: artifact.sq,
                region: artifact.region,
            },
            carried_by: artifact.carried_by,
            tapped: artifact.tapped,
            facing: artifact.facing,
            copied_token: state.artifact_copies.contains(&artifact.id),
            counters: state.artifact_counters.iter()
                .find_map(|&(id, counters)| (id == artifact.id).then_some(counters)),
        })
        .collect();
    let auras = state
        .auras
        .iter()
        .map(|aura| {
            let controller = super::forms::aura_controller(state, aura);
            Aura {
                tapped: state.aura_is_tapped(aura),
                animation: aura.animation,
                copied_from: aura.copied_from,
                id: aura.id,
                card: aura.card,
                copied_token: state.copied_tokens.contains(&aura.id),
                owner: (aura.owner != controller).then(|| Player::seated(aura.owner)),
                controller: Player::seated(controller),
                squares: aura.sq_mask,
                turn_counters: state.aura_turn_counters.iter().find_map(|&(id, count)| {
                    (id == aura.id).then_some(count)
                }),
                border: aura.border,
            }
        })
        .collect();
    let stolen_spells = state
        .units
        .iter()
        .filter(|unit| unit.controller == player)
        .filter_map(|unit| {
            let cards: Vec<_> = state.pith_imp_spells(unit.id, player).collect();
            (!cards.is_empty()).then_some(StolenSpells {
                imp: unit.id,
                cards,
            })
        })
        .collect();
    let private_spells = crate::casting::permanent::visible_casters(state, player)
        .filter_map(|caster| {
            let cards: Vec<_> = crate::casting::permanent::private_spells(state, caster).map(|(_, spell)| spell.card).collect();
            (!cards.is_empty()).then_some(PrivateSpells { caster, cards })
        })
        .collect();
    Observation {
        viewer,
        controlled: None,
        acting_seat: state.turn_controlled.then(|| Player::seated(state.action_seat())),
        pending_control: state.pending_control,
        format: state.format,
        turn: state.turn,
        phase: state.phase,
        active_player: Player::seated(state.active_player),
        prohibited_spells: state.prohibited_spells.iter()
            .map(|&(player, card)| (Player::seated(player), card)).collect(),
        winner: state.winner.map(Player::seated),
        players,
        sites,
        units,
        artifacts,
        auras,
        hand: seat.hand.clone(),
        collection: seat.collection.clone(),
        stolen_spells,
        private_spells,
        flipped_cards: state.flipped_cards.clone(),
        choice_purpose: visible_choices.first().and_then(|&action| state.choice_purpose(action)),
        visible_choices,
        magic_copies: state.magic_copies(player),
        pending_random_spell: state.pending_random_spell(),
        revealed_spells: crate::revelation::public_cards(state),
        pending_casts: crate::casting::reactions::pending_casts(state)
            .map(|(player, card)| (Player::seated(player), card)).collect(),
        stolen_choices: Vec::new(),
        projectile: None,
        damage_redirect: state.damage_redirect.as_ref().map(|redirect| {
            let (recipient, amount) = redirect.incoming();
            DamageRedirectChoice { chooser: Player::seated(redirect.player()), recipient, amount }
        }),
        random: None,
        known_atlas: seat.known_deck_ends(DeckChoice::Atlas),
        known_spellbook: {
            let existing = seat.known_deck_ends(DeckChoice::Spellbook);
            if let Some(card) = crate::casting::permanent::visible_spellbook_top(state, player) {
                Some(KnownDeckEnds { top: Some(card), ..existing.unwrap_or_default() })
            } else {
                existing
            }
        },
        choosing_sleeper: crate::catalog::zone_choices::choosing_sleeper(state, player),
        looked_deck: state.river_look.as_ref().and_then(|look| look.seen(player))
            .or_else(|| crate::catalog::zone_choices::looked_deck(state, player))
            .or_else(|| crate::catalog::minion_drags::looked_deck(state, player)),
        looked_collection: crate::catalog::minion_turn_choices::looked_collection(state, player),
    }
}

/// Public card faces and backs, including continuous effects. No private hand is returned.
pub fn public_hands(state: &GameState) -> [(&[CardId], HandBacks); 2] {
    crate::revelation::hand_visibility(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cards::card_by_name;
    use crate::effects::{NoopRegistry, summon_token_at};
    use crate::engine::{
        DeckChoice, DeckSpec, apply_action_with, create_game_in_format,
    };
    use crate::grid::Region;
    use crate::catalog::pith_imp::StolenSpell;

    fn card(name: &str) -> CardId {
        card_by_name(name).unwrap()
    }

    fn realm() -> GameState {
        let deck = || DeckSpec {
            avatar: card("Avatar of Earth"),
            atlas: vec![card("Valley"); 6],
            spellbook: ["Zap!", "Lash", "Bone Spear"].map(card).repeat(4),
            collection: vec![],
        };
        let mut state = create_game_in_format(
            [deck(), deck()],
            1,
            0,
            GameFormat::Constructed,
        );
        for (sq, site) in state.sites.iter_mut().enumerate() {
            *site = Some(crate::state::Site::played(card("Valley"), 0, sq as u8));
        }
        state
    }

    #[test]
    fn a_public_spellbook_top_is_distinct_from_a_private_look_and_survives_neither_burial_nor_shuffle() {
        let mut state = realm();
        let book = DeckChoice::Spellbook;
        let owner = 0u8.try_into().unwrap();
        let other = 1u8.try_into().unwrap();
        let seen = |s: &GameState| observe(s, other, &NoopRegistry).players[0].revealed_spellbook_top;
        let remembered = |s: &GameState| observe(s, owner, &NoopRegistry).known_spellbook;
        let top = card("Blink");
        // Even if another copy replaces this one, the new top is hidden.
        state.players[0].spellbook = vec![top; 3].into();
        state.players[0].peek_deck_top(book);
        assert_eq!(seen(&state), None);
        assert_eq!(remembered(&state).unwrap().top, Some(top));
        state.players[0].reveal_spellbook_top();
        assert_eq!(seen(&state), Some(top));
        let mut buried = state.clone();
        buried.players[0].put_deck_top_on_bottom(book);
        assert_eq!(seen(&buried), None);
        assert_eq!(remembered(&buried).unwrap().bottom, Some(top));
        let mut drawn = state.clone();
        drawn.players[0].take_spellbook_top();
        assert_eq!(seen(&drawn), None);
        assert_eq!(remembered(&drawn), None);
        crate::search::shuffle(&mut state, 0);
        assert_eq!(seen(&state), None);
        assert_eq!(remembered(&state), None);
    }

    fn change_hidden_faces(hand: &mut [CardId]) {
        // Backs are public. Replace a spell and a site while keeping both totals.
        for (site, replacement) in [(true, "Pond"), (false, "Dodge Roll")] {
            let card_in_hand = hand.iter_mut().find(|c| {
                (c.def().card_type == crate::cards::CardType::Site) == site
            }).unwrap();
            assert_ne!(*card_in_hand, card(replacement));
            *card_in_hand = card(replacement);
        }
    }

    #[test]
    fn hidden_world_changes_do_not_change_opening_observations() {
        let mut first = realm();
        first.sites[4] = Some(crate::state::Site::played(card("Icicle Dome"), 1, 4));
        first.players[1].collection.push(card("Toolbox"));
        let mut second = first.clone();
        second.sites[4] = Some(crate::state::Site::played(card("Deep Snow"), 1, 4));
        change_hidden_faces(&mut second.players[1].hand);
        second.players[1].spellbook[0] = card("Holy Nova");
        second.players[1].atlas[0] = card("Vaults of Zul");
        second.players[1].collection[0] = card("Pith Imp");
        second.players[0].spellbook.reverse();
        second.seed ^= u32::MAX;
        second.next_id += 1;
        second.next_effect_timestamp += 7;
        assert_ne!(
            first.sites[4].unwrap().face_down,
            second.sites[4].unwrap().face_down
        );

        let viewer = 0.try_into().unwrap();
        let observed = observe(&first, viewer, &NoopRegistry);
        assert_eq!(observed, observe(&second, viewer, &NoopRegistry));
        assert_eq!(observed.players[1].collection_count, 1);
        assert_eq!(
            observed.sites[4].unwrap().card,
            first.sites[4].unwrap().card
        );
        assert!(observed.visible_choices.contains(&Action::KeepHand));
        assert!(
            observed
                .visible_choices
                .iter()
                .any(|action| matches!(action, Action::Mulligan { .. }))
        );
    }

    #[test]
    fn declared_draw_choices_remain_visible_when_hidden_piles_change() {
        let viewer = 0.try_into().unwrap();
        let mut first = realm();
        first.phase = Phase::Main;
        first.turn = 3;
        first.sites[3] = Some(crate::state::Site::played(card("Vaults of Zul"), 0, 3));
        let minions = [7, 8].map(|sq| {
            summon_token_at(&mut first, "Bosk Troll", 0, sq, Region::Surface).unwrap()
        });
        let id = first.alloc_id();
        first.artifacts.push(crate::state::Artifact {
            id,
            card: card("Chains of Prometheus"),
            owner: 0,
            controller: 0,
            sq: 3,
            region: Region::Surface,
            carried_by: None,
            tapped: false,
            facing: 0,
        });
        let unit_id = first.players[0].avatar_unit_id;
        let step = |state: &mut GameState, action| {
            apply_action_with::<false, _>(state, 0, action, &NoopRegistry, &mut Vec::new())
                .unwrap();
        };
        step(
            &mut first,
            Action::MoveUnit {
                unit_id,
                dest: Loc {
                    sq: 3,
                    region: Region::Surface,
                },
            },
        );
        let mut second = first.clone();
        second.players[0].spellbook.reverse();
        change_hidden_faces(&mut second.players[1].hand);
        second.seed ^= u32::MAX;

        let observed = observe(&first, viewer, &NoopRegistry);
        assert_eq!(observed, observe(&second, viewer, &NoopRegistry));
        assert_eq!(
            observed.visible_choices,
            (0..=3)
                .map(|sites| Action::DeclareDrawSplit { sites })
                .collect::<Vec<_>>()
        );
        for branch in [&mut first, &mut second] {
            step(branch, Action::DeclareDrawSplit { sites: 1 });
        }
        let observed = observe(&first, viewer, &NoopRegistry);
        assert_eq!(observed, observe(&second, viewer, &NoopRegistry));
        assert_eq!(
            observed.visible_choices,
            [
                Action::DrawChoice {
                    deck: DeckChoice::Atlas
                },
                Action::DrawChoice {
                    deck: DeckChoice::Spellbook
                },
            ]
        );
        assert!(
            observe(&first, 1.try_into().unwrap(), &NoopRegistry)
                .visible_choices
                .is_empty()
        );
        for branch in [&mut first, &mut second] {
            step(
                branch,
                Action::DrawChoice {
                    deck: DeckChoice::Atlas,
                },
            );
        }
        let observed = observe(&first, viewer, &NoopRegistry);
        assert_eq!(observed, observe(&second, viewer, &NoopRegistry));
        assert_eq!(
            observed.visible_choices,
            minions.map(|unit_id| Action::ChooseUnit { unit_id })
        );
    }

    #[test]
    fn deathrite_order_is_visible_only_to_its_chooser() {
        use crate::effects::{HookFn, deal_damage_to_unit_id};
        use crate::engine::check_state_based_with;

        struct Deathrites;
        impl ScriptRegistry for Deathrites {
            fn deathrite(&self, _: CardId) -> Option<HookFn> {
                Some(|_, _| {})
            }
        }
        let mut first = realm();
        first.phase = Phase::Main;
        let minions = [7, 8].map(|sq| {
            summon_token_at(&mut first, "Bosk Troll", 1, sq, Region::Surface).unwrap()
        });
        for id in minions {
            deal_damage_to_unit_id(&mut first, id, 30);
        }
        check_state_based_with::<false, _>(&mut first, &Deathrites, &mut Vec::new());
        let mut second = first.clone();
        change_hidden_faces(&mut second.players[0].hand);
        second.seed ^= u32::MAX;
        let viewer = 1.try_into().unwrap();
        let observed = observe(&first, viewer, &Deathrites);
        assert_eq!(observed, observe(&second, viewer, &Deathrites));
        assert_eq!(
            observed.visible_choices,
            minions.map(|unit_id| Action::OrderDeathrite { unit_id })
        );
        assert!(
            observe(&first, 0.try_into().unwrap(), &Deathrites)
                .visible_choices
                .is_empty()
        );
    }

    #[test]
    fn stolen_spell_identities_stay_with_the_imp_controller() {
        let mut first = realm();
        let imp = summon_token_at(&mut first, "Pith Imp", 1, 4, Region::Surface).unwrap();
        first.pith_spells.push(StolenSpell {
            imp,
            owner: 0,
            card: card("Lash"),
        });
        let mut second = first.clone();
        second.pith_spells[0].card = card("Zap!");

        let observer = 0.try_into().unwrap();
        assert_eq!(
            observe(&first, observer, &NoopRegistry),
            observe(&second, observer, &NoopRegistry)
        );
        let controller = 1.try_into().unwrap();
        assert_eq!(
            observe(&first, controller, &NoopRegistry).stolen_spells,
            [StolenSpells {
                imp,
                cards: vec![card("Lash")]
            },]
        );
        assert_ne!(
            observe(&first, controller, &NoopRegistry),
            observe(&second, controller, &NoopRegistry)
        );
    }

    #[test]
    fn stolen_cast_choices_survive_hidden_slot_shifts_beyond_byte_indices() {
        let mut first = realm();
        first.phase = Phase::Main;
        first.sites[4] = Some(crate::state::Site::played(card("Spire"), 0, 4));
        let own = summon_token_at(&mut first, "Pith Imp", 0, 4, Region::Surface).unwrap();
        let opponent = summon_token_at(&mut first, "Pith Imp", 1, 5, Region::Surface).unwrap();
        let enemy_avatar = first.players[1].avatar_unit_id;
        let idx = first.unit_index(own).unwrap();
        first.units[idx].extra_keywords.0 |= crate::cards::Keywords::SPELLCASTER;
        first.pith_spells.push(StolenSpell {
            imp: own,
            owner: 1,
            card: card("Zap!"),
        });
        first.pith_spells.push(StolenSpell {
            imp: own,
            owner: 1,
            card: card("Arc Lightning"),
        });
        let mut second = first.clone();
        second.pith_spells.swap(0, 1);
        second.pith_spells.splice(
            ..0,
            std::iter::repeat_n(
                StolenSpell {
                    imp: opponent,
                    owner: 0,
                    card: card("Lash"),
                },
                256,
            ),
        );

        for (index, state) in [0, 257].into_iter().zip([&first, &second]) {
            assert!(
                state.actions_with(Player::P0, &NoopRegistry)
                    .iter()
                    .any(|action| {
                        matches!(action, Action::CastSpell { source: CastSource::Stolen(hand_idx), caster_id, .. }
                    if *hand_idx == index && *caster_id == own)
                    })
            );
        }
        let viewer = 0.try_into().unwrap();
        let visible = observe_for_policy(&first, viewer, &NoopRegistry);
        assert_eq!(visible, observe_for_policy(&second, viewer, &NoopRegistry));
        assert!(
            observe(&first, viewer, &NoopRegistry)
                .stolen_choices
                .is_empty()
        );
        let choice = visible.stolen_choices.iter().copied().find(|choice| {
            matches!(choice.cast, StolenCast::Declared(CastTarget::Magic { target_unit: Some(id), .. }) if id == enemy_avatar)
        }).unwrap();
        assert_eq!(
            (choice.imp, choice.occurrence, choice.card),
            (own, 0, card("Zap!"))
        );
        let forged = StolenCastChoice {
            occurrence: 1,
            ..choice
        };
        assert!(resolve_stolen_cast(&first, viewer, forged, &NoopRegistry).is_none());
        assert!(
            resolve_stolen_cast(&second, 1.try_into().unwrap(), choice, &NoopRegistry)
                .is_none()
        );
        for (index, mut state) in [0, 257].into_iter().zip([first, second]) {
            let remaining_count = state.pith_spells.len() - 1;
            let action = resolve_stolen_cast(&state, viewer, choice, &NoopRegistry).unwrap();
            assert!(matches!(action, Action::CastSpell { source: CastSource::Stolen(slot), .. } if slot == index));
            apply_action_with::<false, _>(
                &mut state,
                0,
                action,
                &NoopRegistry,
                &mut Vec::new(),
            )
            .unwrap();
            assert_eq!(state.pith_spells.len(), remaining_count);
            assert_eq!(state.players[1].cemetery.as_slice(), &[card("Zap!")]);
            assert_eq!(
                state.pith_imp_spells(own, 0).collect::<Vec<_>>(),
                [card("Arc Lightning")]
            );
        }
    }

    #[test]
    fn a_private_look_remembers_only_faces_still_distinguishable_after_departures() {
        let mut state = realm();
        let viewer = 1.try_into().unwrap();
        let view = |s: &GameState| observe(s, viewer, &NoopRegistry).players[0].clone();
        let seat = &mut state.players[0];
        let spell = card("Zap!");
        seat.hand = vec![spell, spell, card("Deep Snow"), card("Icicle Dome")];
        seat.show_hand_to_opponent();
        seat.hand.push(card("Polar Bears"));
        seat.reveal_into_hand(card("Blink"));
        assert_eq!(view(&state).revealed_hand.len(), 5);
        assert_eq!(public_hands(&state)[0].0, [card("Blink")]);
        let mut left = state.clone();
        let mut right = state.clone();
        for (branch, index) in [(&mut left, 2), (&mut right, 3)] {
            branch.players[0].remove_hidden_hand_card(index, |_| true, |c| c.def().card_type == crate::cards::CardType::Site);
            branch.players[0].remove_hand_card(0);
        }
        assert_eq!(view(&left), view(&right));
        assert_eq!(view(&left).revealed_hand, [spell, card("Blink")]);
        assert_eq!(view(&state).revealed_hand.len(), 5);
        assert_eq!(public_hands(&left)[0].0, [card("Blink")]);
    }

    #[test]
    fn public_departure_forgets_one_equal_copy_without_exposing_its_slot() {
        let mut state = realm();
        let spell = card("Zap!");
        state.players[0].hand.clear();
        state.players[0].reveal_into_hand(spell);
        state.players[0].hand.push(spell);
        state.players[0].reveal_into_hand(spell);
        let viewer = 1.try_into().unwrap();
        assert_eq!(
            observe(&state, viewer, &NoopRegistry).players[0].revealed_hand,
            [spell, spell]
        );
        let mut first = state.clone();
        let mut second = state.clone();
        crate::effects::discard_at(&mut first, 0, 0);
        crate::effects::discard_at(&mut second, 0, 1);
        let visible = observe(&first, viewer, &NoopRegistry);
        assert_eq!(visible, observe(&second, viewer, &NoopRegistry));
        assert_eq!(visible.players[0].revealed_hand, [spell]);
        assert_eq!(
            observe(&state, viewer, &NoopRegistry).players[0].revealed_hand,
            [spell, spell]
        );
    }

    #[test]
    fn continuous_disclosure_preserves_prior_faces_and_backs() {
        let mut state = realm();
        state.turn = 3;
        state.players[0].reveal_into_hand(card("Toolbox"));
        state.players[0].reveal_back_into_hand(card("Zap!"));
        let viewer = 1.try_into().unwrap();
        let avatar = state.unit_index(state.players[0].avatar_unit_id).unwrap();
        state.units[avatar].sq = 0;
        let source = summon_token_at(&mut state, "Swiven Scout", 1, 3, Region::Surface).unwrap();
        let index = state.unit_index(source).unwrap();
        state.units[index].entered_turn = 1;
        let prior = observe(&state, viewer, &NoopRegistry);
        assert_eq!(prior.players[0].revealed_hand, [card("Toolbox")]);
        state.units[index].temp_movement = 1;
        let visible = observe(&state, viewer, &NoopRegistry);
        assert_eq!(visible.players[0].revealed_hand, state.players[0].hand.as_slice());
        assert_eq!(visible.players[0].revealed_hand_backs, HandBacks::default());
        state.units[index].silenced = true;
        let hidden = observe(&state, viewer, &NoopRegistry);
        assert_eq!(hidden.players[0].revealed_hand, [card("Toolbox")]);
        assert_eq!(hidden.players[0].revealed_hand_backs.spell, 1);
    }

    #[test]
    fn anonymous_hand_reveals_distinguish_backs_and_hide_spell_identities() {
        let viewer = 1.try_into().unwrap();
        let mut first = realm();
        let mut second = first.clone();
        let mut site = first.clone();
        let spell = card("Zap!");
        let slot = first.players[0].hand.len();
        first.players[0].reveal_back_into_hand(spell);
        second.players[0].reveal_back_into_hand(card("Toolbox"));
        site.players[0].reveal_back_into_hand(card("Valley"));
        let visible = observe(&first, viewer, &NoopRegistry);
        assert_eq!(visible, observe(&second, viewer, &NoopRegistry));
        assert_eq!(visible.players[0].revealed_hand_backs.spell, 1);
        assert!(visible.players[0].revealed_hand.is_empty());
        assert_eq!(
            observe(&site, viewer, &NoopRegistry).players[0]
                .revealed_hand_backs
                .site,
            1
        );

        // A public departure can be the known anonymous copy or an equal copy.
        first.players[0].hand.push(spell);
        second.clone_from(&first);
        crate::effects::discard_at(&mut first, 0, slot);
        crate::effects::discard_at(&mut second, 0, slot + 1);
        let visible = observe(&first, viewer, &NoopRegistry);
        assert_eq!(visible, observe(&second, viewer, &NoopRegistry));
        assert_eq!(visible.players[0].revealed_hand_backs.spell, 0);
    }

    #[test]
    fn a_disguised_site_play_forgets_every_compatible_hand_reveal() {
        let mut state = realm();
        state.phase = Phase::Main;
        state.turn = 3;
        state.sites[3] = None;
        state.players[0].hand.clear();
        state.players[0].reveal_into_hand(card("Icicle Dome"));
        state.players[0].reveal_into_hand(card("Deep Snow"));
        state.players[0].reveal_into_hand(card("Zap!"));
        state.players[0].reveal_back_into_hand(card("Valley"));
        state.players[0].reveal_back_into_hand(card("Lash"));
        let viewer = 1.try_into().unwrap();

        let [first, second] = [0, 1].map(|hand_idx| {
            let mut branch = state.clone();
            let action = Action::AvatarPlaySite { hand_idx, sq: 3 };
            apply_action_with::<false, _>(&mut branch, 0, action, &NoopRegistry, &mut Vec::new())
                .unwrap();
            observe(&branch, viewer, &NoopRegistry)
        });
        assert_eq!(first, second);
        assert_eq!(first.players[0].revealed_hand, [card("Zap!")]);
        assert_eq!(first.players[0].revealed_hand_backs.site, 0);
        assert_eq!(first.players[0].revealed_hand_backs.spell, 1);
    }
}
