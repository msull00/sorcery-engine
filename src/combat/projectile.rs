use crate::catalog::forced_travel::Drag;
use crate::cards::CardId;
use crate::damage::prevention::DamageBatch;
use crate::ecs::driver::Driver;
use crate::ecs::frame::FrameId;
use crate::effects::{EffectCtx, HookKind, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply, CardinalDirection, check_state_based_with, DamageOrigin};
use crate::grid::{GRID_H, GRID_W, Loc, Region, bit};
use crate::movement::{MovePath, steps_from, walk};
use crate::stackvec::StackVec;
use crate::state::{GameState, Mutation, Phase, PlayerId, Unit};
use crate::unit_magic::FinalZone;
use smallvec::SmallVec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
#[cfg_attr(feature = "ecs-replay", serde(tag = "variant", content = "fields"))]
enum ShotPattern {
    Volley,
    Explode,
    PierceAll,
    PierceOptional,
    DisableAdjacent,
    Ranged {
        range: u8,
    },
    #[cfg_attr(feature = "ecs-replay", serde(rename = "VolcanicEruption"))]
    DistinctDirections {
        used_directions: u8,
        subsurface: Region,
    },
    /// A projectile from a unit's ability or from a spell's sacrificed unit, dealing fixed damage.
    Ability {
        damage: i16,
        #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
        element: Option<crate::cards::Element>,
        #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "std::ops::Not::not"))]
        spell: bool,
        #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
        sacrifice: Option<u16>,
    },
    /// An artifact its bearer throws as a piercing projectile. It lands where its flight ends.
    Throw { damage: i16, artifact: u16 },
    Drag(Drag),
    /// Holy Water: banish an Evil minion, or Ward any other.
    Purify,
    /// Ball Lightning: damage 4, 2, 1 with a new direction after each impact. `first` is where the
    /// ball began; allies and the caster are safe there until it has left (`left`). `bounced` is
    /// the unit just hit, which the next leg does not hit at once.
    Ball {
        stage: u8,
        first: u8,
        left: bool,
        #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
        bounced: Option<u16>,
        #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
        previous: Option<CardinalDirection>,
    },
}

use crate::generated_rule_permissions::{ShotRule, ShotTrigger};

impl ShotPattern {
    /// The unit that shot from its own location and is sacrificed once the flight ends.
    fn sacrifice(self) -> Option<u16> {
        match self {
            Self::Ability { sacrifice, .. } => sacrifice,
            _ => None,
        }
    }

    fn pierces(self) -> bool {
        matches!(self, Self::PierceAll | Self::PierceOptional | Self::Throw { .. })
    }
}

pub(crate) fn ranged_range(state: &GameState, unit: &Unit) -> u8 {
    if unit.is_disabled() {
        return 0;
    }
    let mut range = crate::abilities_layer::active_cards(state, unit)
        .into_iter().map(|card| card.def().ranged).max().unwrap_or(0);
    // Equipment and other grants cannot add Ranged to an unmodifiable bearer.
    if state.unit_cannot_be_modified(unit) {
        return range;
    }
    if state.has_tower_abilities(unit) || unit.mutation == Some(Mutation::Ranged) {
        range = range.max(1);
    }
    let equipped = state.artifacts_modify(unit);
    for artifact in state.artifacts.iter().filter(|_| equipped) {
        if artifact.carried_by != Some(unit.id) || state.artifact_silenced_by_acid_rain(artifact) {
            continue;
        }
        let granted = artifact.card.equipment_ranged_range();
        range = range.max(granted);
    }
    if range > 0 && !state.unit_ignores_site_abilities(unit) {
        for at in crate::ecs::geometry::locations(state, unit) {
            if at.region == Region::Surface
                && state.sites[at.sq as usize].is_some_and(|site| {
                    site.card.extends_surface_range()
                        && !site.is_rubble
                        && !site.silenced
                        && !crate::courts::site_is_disabled(state, &site)
                })
                && !state.site_is_silenced(at.sq)
            {
                range = range.saturating_add(1);
            }
        }
    }
    range
}

pub(crate) fn shoot_site_projectile<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    site: &crate::state::Site,
    direction: CardinalDirection,
    damage: i16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    install(
        state,
        ProjectileFlow {
            player,
            zone: None,
            card: site.card,
            caster: None,
            origin: Loc {
                sq: site.sq,
                region: Region::Surface,
            },
            choose_origin: false,
            pattern: ShotPattern::Ability { damage, element: None, spell: false, sacrifice: None },
            direction: Some(direction),
            remaining: 1,
            piercing: None,
            post_strike_steps: 0,
            prevention: None,
        },
    );
    resume::<TRACE, R>(state, registry, trace);
}

/// A fixed-damage projectile that is not one of the projectile spells.
#[derive(Clone, Copy, Debug)]
pub(crate) struct UnitShot {
    pub damage: i16,
    /// `None` lets the shooter's controller choose when the shot is taken.
    pub direction: Option<CardinalDirection>,
    /// The spell that casts the shot. Its card goes to the cemetery afterwards and kills credit Magic.
    pub spell: Option<SpellShot>,
    /// The origin unit is sacrificed after the flight, and the shot cannot hit it.
    pub sacrifice: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct SpellShot {
    pub card: CardId,
    pub owner: PlayerId,
    pub copied: bool,
    pub caster: Option<u16>,
}

impl UnitShot {
    pub(crate) const fn new(damage: i16) -> Self {
        Self { damage, direction: None, spell: None, sacrifice: false }
    }

    pub(crate) const fn facing(mut self, direction: CardinalDirection) -> Self {
        self.direction = Some(direction);
        self
    }
}

/// Shoots a projectile from `origin`'s location. An ability shot credits the unit and
/// transfers no card; an oversized origin chooses which of its locations the shot leaves from.
pub(crate) fn shoot_from_unit<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    origin: &Unit,
    shot: UnitShot,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    queue_unit_shot(state, player, origin, shot, None);
    resume::<TRACE, R>(state, registry, trace);
}

/// Registered hooks can declare a shot before the driver resumes it with the caller's registry.
pub(crate) fn queue_unit_shot(
    state: &mut GameState,
    player: PlayerId,
    origin: &Unit,
    shot: UnitShot,
    element: Option<crate::cards::Element>,
) {
    let spell = shot.spell;
    install(
        state,
        ProjectileFlow {
            player,
            zone: spell.map(|s| FinalZone::resolved(s.card, s.owner, s.copied)),
            card: spell.map_or(origin.card, |spell| spell.card),
            caster: spell.map_or(Some(origin.id), |spell| spell.caster),
            origin: Loc { sq: origin.sq, region: origin.region },
            choose_origin: origin.footprint.is_some(),
            pattern: ShotPattern::Ability {
                damage: shot.damage,
                element,
                spell: spell.is_some(),
                sacrifice: shot.sacrifice.then_some(origin.id),
            },
            direction: shot.direction,
            remaining: 1,
            piercing: None,
            post_strike_steps: 0,
            prevention: None,
        },
    );
}

/// The caller resumes the flight with its registry.
pub(crate) fn queue_throw(
    state: &mut GameState,
    player: PlayerId,
    bearer: &Unit,
    artifact: &crate::state::Artifact,
    damage: i16,
    direction: CardinalDirection,
) {
    install(
        state,
        ProjectileFlow {
            player,
            zone: None,
            card: artifact.card,
            caster: Some(bearer.id),
            origin: Loc { sq: bearer.sq, region: bearer.region },
            choose_origin: bearer.footprint.is_some(),
            pattern: ShotPattern::Throw { damage, artifact: artifact.id },
            direction: Some(direction),
            remaining: 1,
            piercing: None,
            post_strike_steps: 0,
            prevention: None,
        },
    );
}

/// The caller resumes the flight with its registry.
pub(crate) fn queue_purifying_shot(
    state: &mut GameState,
    player: PlayerId,
    bearer: &Unit,
    card: CardId,
    direction: CardinalDirection,
) {
    install(
        state,
        ProjectileFlow {
            player,
            zone: None,
            card,
            caster: Some(bearer.id),
            origin: Loc { sq: bearer.sq, region: bearer.region },
            choose_origin: bearer.footprint.is_some(),
            pattern: ShotPattern::Purify,
            direction: Some(direction),
            remaining: 1,
            piercing: None,
            post_strike_steps: 0,
            prevention: None,
        },
    );
}

pub(crate) fn shoot_ranged<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    player: PlayerId,
    unit_id: u16,
    direction: CardinalDirection,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) -> Result<(), &'static str> {
    let index = state.unit_index(unit_id).ok_or("no ranged shooter")?;
    let unit = state.units[index];
    let range = ranged_range(state, &unit);
    if range == 0 || !crate::combat::can_move_or_attack(state, player, &unit) {
        return Err("unit cannot shoot");
    }
    state.units[index].tapped = true;
    launch_ranged::<TRACE, R>(state, player, index, range, direction, registry, trace);
    Ok(())
}

pub(crate) fn launch_ranged<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, player: PlayerId, index: usize, range: u8,
    direction: CardinalDirection, registry: &R, trace: &mut Vec<TraceHit>,
) {
    let unit = state.units[index];
    let unit_id = unit.id;
    state.units[index].begin_interaction();
    install(
        state,
        ProjectileFlow {
            player,
            zone: None,
            card: unit.card,
            caster: Some(unit_id),
            origin: Loc {
                sq: unit.sq,
                region: unit.region,
            },
            choose_origin: unit.footprint.is_some(),
            pattern: ShotPattern::Ranged { range },
            direction: Some(direction),
            remaining: 1,
            piercing: None,
            post_strike_steps: 0,
            prevention: None,
        },
    );
    resume::<TRACE, R>(state, registry, trace);
}

const MAX_PATH: usize = if GRID_W > GRID_H { GRID_W } else { GRID_H };


#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct PiercingFlight {
    path: [Option<u8>; MAX_PATH],
    hits: [Option<u16>; MAX_PATH],
    next_location: usize,
    next_damage: usize,
}

impl PiercingFlight {
    fn next_square(&self) -> Option<u8> {
        self.path.get(self.next_location).copied().flatten()
    }

    fn optional_damage(&self,card:CardId) -> Option<(u16, i16)> {
        let ShotRule::PierceOptional {damage} = card.shot_rule()? else {return None};
        let amount = *damage.get(self.next_damage)?;
        self.hits[self.next_damage].map(|id| (id, amount))
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct ProjectileFlow {
    player: PlayerId,
    /// The spell and its original caster can differ from the projectile's shooter.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    zone: Option<FinalZone>,
    card: CardId,
    caster: Option<u16>,
    origin: Loc,
    pattern: ShotPattern,
    #[cfg_attr(
        feature = "ecs-replay",
        serde(skip_serializing_if = "std::ops::Not::not")
    )]
    choose_origin: bool,
    direction: Option<CardinalDirection>,
    remaining: u16,
    piercing: Option<PiercingFlight>,
    /// Each copy of a ranged strike follow-up grants a separate optional step.
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "no_steps"))]
    post_strike_steps: usize,
    #[cfg_attr(feature = "ecs-replay", serde(skip_serializing_if = "Option::is_none"))]
    prevention: Option<DamageBatch>,
}

#[cfg(feature = "ecs-replay")]
fn no_steps(n: &usize) -> bool { *n == 0 }

impl ProjectileFlow {
    /// The unit whose locations the shot may leave from.
    fn origin_unit(self) -> Option<u16> {
        self.pattern.sacrifice().or(self.caster)
    }

    fn chooser(self) -> PlayerId {
        self.prevention.as_ref().map_or(self.player, DamageBatch::chooser)
    }

    pub(crate) fn source(&self) -> CardId {
        self.card
    }

    pub(crate) fn transfer_spell(self, state: &mut GameState) {
        if let Some(zone) = self.zone {
            zone.transfer(state);
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Projectile(Box<Driver<ProjectileFlow, Action, ()>>);

#[cfg(feature = "ecs-replay")]
impl serde::Serialize for Projectile {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(serde::Serialize)]
        struct Snapshot<'a> {
            #[serde(flatten)]
            flow: ProjectileFlow,
            frame: &'a Driver<ProjectileFlow, Action, ()>,
        }
        Snapshot {
            flow: self.payload(),
            frame: &self.0,
        }
        .serialize(serializer)
    }
}

impl Projectile {
    fn payload(&self) -> ProjectileFlow {
        *self.0.root_payload().expect("projectile frame")
    }

    fn payload_mut(&mut self) -> &mut ProjectileFlow {
        let root = self.0.top().expect("projectile frame");
        self.0.payload_mut(root).expect("ready projectile frame")
    }

    pub(crate) fn source(&self) -> CardId {
        self.payload().card
    }

    pub(crate) fn first_impact(
        &self,
        state: &GameState,
        direction: CardinalDirection,
        region: Option<Region>,
    ) -> StackVec<u16, 40> {
        let mut flow = self.payload();
        flow.direction = Some(direction);
        if let Some(region) = region {
            flow.origin.region = region;
        }
        flow.candidates(state)
    }

    pub(crate) fn pending_damage_target(&self) -> Option<u16> {
        let spell = self.payload();
        if let Some(damage) = &spell.prevention {
            let mut choices = damage.choices();
            let first = choices.next()?;
            return choices.next().is_none().then_some(first.unit_id);
        }
        spell.piercing?.optional_damage(spell.card).map(|(id, _)| id)
    }

    pub(crate) fn decision(&self) -> Option<&crate::ecs::driver::Decision<Action>> {
        self.0.decision()
    }

    fn accept(&mut self, player: PlayerId, action: Action) -> Result<(), &'static str> {
        let decision = self.0.decision().ok_or("illegal projectile choice")?;
        let player = player.try_into().map_err(|_| "illegal projectile choice")?;
        self.0
            .respond(decision.id(), player, &action)
            .map_err(|_| "illegal projectile choice")?;
        Ok(())
    }
}

fn install(state: &mut GameState, flow: ProjectileFlow) {
    let ids = state.frame_ids;
    let mut driver = Driver::from_ids(ids);
    driver
        .push(None, flow)
        .expect("available projectile frame ID");
    state.frame_ids = driver.ids();
    state.projectile = Some(Projectile(Box::new(driver)));
}

fn ask(state: &mut GameState, spell: ProjectileFlow) {
    let mut choices = SmallVec::<[Action; 4]>::new();
    spell.offer(state, spell.chooser(), |action| choices.push(action));
    let ids = state.frame_ids;
    let Projectile(driver) = state.projectile.as_mut().expect("pending projectile");
    driver.sync_ids(ids);
    let root = driver.top().expect("projectile frame");
    driver
        .ask_choices(
            root,
            spell.chooser().try_into().expect("valid projectile chooser"),
            choices,
        )
        .expect("available projectile decision");
    state.frame_ids = driver.ids();
}

pub(crate) fn start_distinct_directions<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let Some(ShotTrigger::DistinctDirections { shots, .. }) = ctx.source_card.shot_trigger() else {return};
    let subsurface = if state.terrain_masks().water & bit(ctx.sq) != 0 {
        Region::Underwater
    } else {
        Region::Underground
    };
    install(
        state,
        ProjectileFlow {
            player: ctx.controller,
            zone: None,
            card: ctx.source_card,
            caster: None,
            origin: Loc {
                sq: ctx.sq,
                region: Region::Surface,
            },
            pattern: ShotPattern::DistinctDirections {
                used_directions: 0,
                subsurface,
            },
            choose_origin: false,
            direction: None,
            remaining: shots,
            piercing: None,
            post_strike_steps: 0,
            prevention: None,
        },
    );
    resume::<TRACE, R>(state, registry, trace);
}

pub(crate) fn is_projectile_spell(card: CardId) -> bool {
    card.shot_rule().is_some()
}

pub(crate) fn start_cast(
    state: &mut GameState,
    spell: ShotRule,
    ctx: EffectCtx,
    mut zone: FinalZone,
    x: u16,
) {
    let (pattern, remaining) = match spell {
        ShotRule::Volley {count,banish_recast,..} => {
            zone.banish &= banish_recast;
            (ShotPattern::Volley, count.unwrap_or(x))
        }
        ShotRule::Explode {..} => (ShotPattern::Explode,1),
        ShotRule::PierceAll {..} => (ShotPattern::PierceAll,1),
        ShotRule::PierceOptional {..} => (ShotPattern::PierceOptional,1),
        ShotRule::DisableAdjacent {..} => (ShotPattern::DisableAdjacent,1),
        ShotRule::Bounce {damage} => (ShotPattern::Ball { stage:0,first:ctx.sq,left:false,bounced:None,previous:None },damage.len() as u16),
    };
    install(
        state,
        ProjectileFlow {
            player: ctx.controller,
            zone: Some(zone),
            card: ctx.source_card,
            caster: ctx.source_unit,
            origin: Loc {
                sq: ctx.sq,
                region: ctx.region,
            },
            choose_origin: ctx
                .source_unit
                .and_then(|id| state.unit_index(id))
                .is_some_and(|i| state.units[i].footprint.is_some()),
            pattern,
            direction: None,
            remaining,
            piercing: None,
            post_strike_steps: 0,
            prevention: None,
        },
    );
}

pub(crate) fn flight_locations(
    state: &GameState,
    origin: Loc,
    direction: CardinalDirection,
    vwrap: bool,
) -> impl Iterator<Item = (u8, u8)> + use<> {
    let terrain = state.terrain_masks();
    let vwrap = vwrap && !state.edge_crossings_forbidden();
    let copse_mask = crate::catalog::site_triggers::impenetrable_copse_mask(state);
    let mut regions = crate::ecs::geometry::regions_at(state, origin);
    let mut next = Some(origin.sq);
    let mut visited = 0u32;
    std::iter::from_fn(move || {
        let at = next?;
        let square = bit(at);
        if at != origin.sq && copse_mask & square != 0 {
            return None;
        }
        if visited & square != 0 {
            return None;
        }
        for region in [
            Region::Surface,
            Region::Underground,
            Region::Underwater,
            Region::Void,
        ] {
            let sites = terrain.locations(region)
                | if region == Region::Void {
                    terrain.void_overlap
                } else {
                    0
                };
            if sites & square == 0 {
                regions &= !(1 << region as u8);
            }
        }
        if regions == 0 {
            return None;
        }
        visited |= square;
        next = direction.adjacent_vwrap(at, terrain.wrap, vwrap);
        Some((at, regions))
    })
}

fn flight_path(
    state: &GameState,
    origin: Loc,
    direction: CardinalDirection,
    vwrap: bool,
) -> [Option<u8>; MAX_PATH] {
    let mut path = [None; MAX_PATH];
    for (slot, (square, _)) in path
        .iter_mut()
        .zip(flight_locations(state, origin, direction, vwrap))
    {
        *slot = Some(square);
    }
    path
}

impl ProjectileFlow {
    fn has_truesight(self, state: &GameState) -> bool {
        self.caster
            .is_some_and(|caster| state.has_truesight(caster))
    }

    /// Whether the shot may hit `unit` at `at`: never its own side at its origin, except Ball
    /// Lightning, which is only safe from the first location until it leaves.
    fn may_hit(self, unit: &Unit, at: u8) -> bool {
        match self.pattern {
            ShotPattern::Ball { first, left, bounced, .. } => {
                let own = unit.controller == self.player || Some(unit.id) == self.caster;
                !(own && at == first && !left) && !(at == self.origin.sq && Some(unit.id) == bounced)
            }
            _ => (at != self.origin.sq || unit.controller != self.player) && Some(unit.id) != self.caster,
        }
    }

    fn candidates_at(
        self,
        state: &GameState,
        at: u8,
        regions: u8,
        truesight: bool,
    ) -> StackVec<u16, 40> {
        let mut hits = StackVec::new();
        for unit in &state.units {
            if crate::ecs::geometry::locations(state, unit).any(|location| {
                location.sq == at
                    && crate::ecs::geometry::regions_at(state, location) & regions != 0
            }) && self.may_hit(unit, at)
                && Some(unit.id) != self.pattern.sacrifice()
                && (unit.is_avatar || !unit.stealth || truesight)
                && !crate::catalog::minion_combat::projectiles_fly_over(state, unit)
                && !self
                    .piercing
                    .is_some_and(|flight| flight.hits.contains(&Some(unit.id)))
            {
                hits.push(unit.id);
            }
        }
        hits
    }

    fn wraps_vertical(self, state: &GameState) -> bool {
        self.caster
            .and_then(|id| state.unit_index(id))
            .is_some_and(|i| crate::catalog::minion_restrictions::projectile_wraps_vertical(state, &state.units[i]))
    }

    fn piercing_flight(self, state: &GameState, direction: CardinalDirection) -> PiercingFlight {
        PiercingFlight {
            path: flight_path(state, self.origin, direction, self.wraps_vertical(state)),
            hits: [None; MAX_PATH],
            next_location: 0,
            next_damage: 0,
        }
    }

    /// The last location the projectile reaches before a border or a blocker stops it.
    fn landing(self, state: &GameState, direction: CardinalDirection) -> Loc {
        flight_locations(state, self.origin, direction, self.wraps_vertical(state))
            .take_while(|&(at, regions)| {
                !crate::catalog::minion_modifiers::blocks_enemy_projectile(state, self.player, at, regions)
            })
            .last()
            .map_or(self.origin, |(sq, _)| Loc { sq, ..self.origin })
    }

    fn impact(self, state: &GameState) -> Option<(u8, u8, StackVec<u16, 40>)> {
        let direction = self.direction?;
        let truesight = self.has_truesight(state);
        let locations = flight_locations(state, self.origin, direction, self.wraps_vertical(state));
        if let Some(flight) = self.piercing {
            for (at, regions) in locations {
                if crate::catalog::minion_modifiers::blocks_enemy_projectile(state, self.player, at, regions) {
                    return None;
                }
                if Some(at) == flight.next_square() {
                    return Some((at, regions, self.candidates_at(state, at, regions, truesight)));
                }
            }
            return None;
        }
        let limit = match self.pattern {
            ShotPattern::Volley => match self.card.shot_rule() { Some(ShotRule::Volley {range:Some(n),..}) => usize::from(n)+1,_=>MAX_PATH },
            ShotPattern::Ranged { range } => usize::from(range) + 1,
            _ => MAX_PATH,
        };
        for (at, regions) in locations.take(limit) {
            if crate::catalog::minion_modifiers::blocks_enemy_projectile(state, self.player, at, regions) {
                break;
            }
            let hits = self.candidates_at(state, at, regions, truesight);
            if !hits.is_empty() {
                return Some((at, regions, hits));
            }
        }
        None
    }

    fn candidates(self, state: &GameState) -> StackVec<u16, 40> {
        self.impact(state).map(|(_, _, hits)| hits).unwrap_or_default()
    }

    fn finish_shot(&mut self) {
        self.remaining -= 1;
        if matches!(
            self.pattern,
            ShotPattern::DistinctDirections { .. }
        ) || matches!(self.card.shot_rule(), Some(ShotRule::Volley {redirect:true,..})) {
            self.direction = None;
        }
    }

    fn follow_up_steps(self, state: &GameState) -> impl Iterator<Item = Loc> + '_ {
        self.caster
            .filter(|_| self.post_strike_steps != 0)
            .and_then(|id| state.unit_index(id))
            .map(|index| &state.units[index])
            .filter(|unit| {
                unit.controller == self.player
                    && !unit.is_disabled()
                    && !unit.marked_for_death
            })
            .into_iter()
            .flat_map(|unit| steps_from(state, unit, state.terrain_masks()))
    }

    fn offer(self, state: &GameState, player: PlayerId, mut add: impl FnMut(Action)) {
        if player != self.chooser() {
            return;
        }
        if let Some(damage) = &self.prevention {
            for choice in damage.choices() {
                for effect in choice.effects(state) {
                    add(Action::ChooseDamagePrevention { unit_id: choice.unit_id, effect });
                }
            }
            return;
        }
        if self.remaining == 0 {
            let mut steps = self.follow_up_steps(state).peekable();
            if steps.peek().is_some() {
                add(Action::ChooseStep { dest: None });
                for dest in steps {
                    add(Action::ChooseStep { dest: Some(dest) });
                }
            }
            return;
        }
        if self.choose_origin {
            if let Some(index) = self.origin_unit().and_then(|id| state.unit_index(id)) {
                let shooter = &state.units[index];
                // A square is enough for ordinary footprints. Megamoeba and
                // other units occupying both levels must specify the region.
                let origins: SmallVec<[Loc; 4]> = crate::ecs::geometry::locations(state, shooter).collect();
                let (mut seen, mut ambiguous) = (0, 0);
                for at in &origins {
                    ambiguous |= seen & bit(at.sq);
                    seen |= bit(at.sq);
                }
                for at in origins {
                    if ambiguous & bit(at.sq) != 0 {
                        add(Action::ChooseEntityAt { entity_id: shooter.id, at });
                    } else {
                        add(Action::ChooseProjectileOrigin { sq: at.sq });
                    }
                }
            }
            return;
        }
        if self.direction.is_none() {
            for direction in CardinalDirection::ALL {
                match self.pattern {
                    ShotPattern::DistinctDirections {
                        used_directions,
                        subsurface,
                    } => {
                        if used_directions & (1 << direction as u8) == 0 {
                            for region in [Region::Surface, subsurface] {
                                add(Action::ChooseTrapProjectile { direction, region });
                            }
                        }
                    }
                    ShotPattern::Ball { previous: Some(last), .. } if direction == last => {}
                    _ => add(Action::ChooseDirection { direction }),
                }
            }
        } else if self.pattern == ShotPattern::PierceOptional
            && self.piercing.is_some_and(|flight| {
                flight.next_square().is_none()
                    && flight
                        .optional_damage(self.card)
                        .is_some_and(|(id, _)| state.unit_index(id).is_some())
            })
        {
            for deal in [true, false] {
                add(Action::ChooseDamage { origin: DamageOrigin::Projectile, deal });
            }
        } else {
            for &unit_id in &self.candidates(state) {
                add(Action::ChooseProjectileHit { unit_id });
            }
        }
    }
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let spell = state
        .projectile
        .as_ref()
        .ok_or("no projectile spell pending")?
        .payload();
    let mut offered = false;
    spell.offer(state, player, |choice| offered |= choice == action);
    if !offered {
        return Err("illegal projectile choice");
    }
    state
        .projectile
        .as_mut()
        .expect("pending projectile")
        .accept(player, action)?;
    match action {
        Action::ChooseEntityAt { at, .. } => {
            let current = state.projectile.as_mut().unwrap().payload_mut();
            current.origin = at;
            current.choose_origin = false;
        }
        Action::ChooseProjectileOrigin { sq } => {
            let index = state.unit_index(spell.origin_unit().unwrap()).unwrap();
            let at = crate::ecs::geometry::locations(state, &state.units[index])
                .find(|at| at.sq == sq)
                .expect("offered origin");
            let current = state.projectile.as_mut().unwrap().payload_mut();
            current.origin = at;
            current.choose_origin = false;
        }
        Action::ChooseDirection { direction } => {
            let piercing = spell.pattern.pierces().then(|| spell.piercing_flight(state, direction));
            let spell = state.projectile.as_mut().unwrap().payload_mut();
            spell.direction = Some(direction);
            spell.piercing = piercing;
        }
        Action::ChooseTrapProjectile { direction, region } => {
            let current = state.projectile.as_mut().unwrap().payload_mut();
            let ShotPattern::DistinctDirections {
                used_directions, ..
            } = &mut current.pattern
            else {
                unreachable!("offered Trap projectile");
            };
            *used_directions |= 1 << direction as u8;
            current.origin.region = region;
            current.direction = Some(direction);
        }
        Action::ChooseProjectileHit { unit_id } => {
            if spell.piercing.is_some() {
                record_piercing_hit::<TRACE>(state, Some(unit_id), trace);
            } else {
                hit::<TRACE, R>(state, unit_id, registry, trace);
            }
        }
        Action::ChooseDamage { origin: DamageOrigin::Projectile, deal } => {
            let flight = state
                .projectile
                .as_mut()
                .unwrap()
                .payload_mut()
                .piercing
                .as_mut()
                .unwrap();
            let damage = flight.optional_damage(spell.card).expect("Ice Lance damage pending");
            flight.next_damage += 1;
            if deal {
                state
                    .kill_credit
                    .record(crate::ecs::credit::Cause::Magic, spell.caster, None);
                resolve_damage::<TRACE, R>(state, spell.card, [damage], registry, trace);
            }
        }
        Action::ChooseDamagePrevention { unit_id, effect } => {
            let mut damage = state.projectile.as_mut().unwrap().payload_mut().prevention
                .take().expect("offered damage prevention");
            damage.prevent(state, unit_id, effect);
            advance_damage::<TRACE, R>(state, spell.card, damage, registry, trace);
        }
        Action::ChooseStep { dest } => {
            // Release the shot while walking. A step can open another
            // projectile or a settlement before the next optional step.
            let pending = if spell.post_strike_steps > 1 {
                let (id, mut flow) = take_frame(state).expect("offered post-strike step");
                flow.post_strike_steps -= 1;
                Some((id, flow))
            } else {
                complete::<TRACE, R>(state, spell, registry, trace);
                None
            };
            if let Some(dest) = dest {
                let path = MovePath::from_steps(&[dest]).expect("offered one-step path");
                walk::<TRACE, R>(
                    state,
                    spell.caster.expect("Kite Archer source"),
                    path,
                    registry,
                    trace,
                );
            }
            if let Some((id, flow)) = pending && state.phase != Phase::Over {
                use crate::resolution::death;
                if state.death_flow.is_some() || death::wait_for_arrival(state) {
                    death::attach_caller(state, Some(id), death::Continuation::Projectile { id, flow });
                } else {
                    resume_after_deaths::<TRACE, R>(state, id, flow, registry, trace);
                }
            }
            return Ok(());
        }
        _ => unreachable!(),
    }
    if state.death_flow.is_none() {
        resume::<TRACE, R>(state, registry, trace);
    }
    Ok(())
}

fn record_piercing_hit<const TRACE: bool>(
    state: &mut GameState,
    id: Option<u16>,
    trace: &mut Vec<TraceHit>,
) {
    let spell = state.projectile.as_mut().unwrap().payload_mut();
    let card = spell.card;
    let flight = spell.piercing.as_mut().unwrap();
    flight.hits[flight.next_location] = id;
    flight.next_location += 1;
    if let Some(id) = id {
        trace_hit::<TRACE>(state, id, card, trace);
    }
}

fn trace_hit<const TRACE: bool>(
    state: &GameState,
    id: u16,
    source: CardId,
    trace: &mut Vec<TraceHit>,
) {
    if TRACE && let Some(index) = state.unit_index(id) {
        let unit = state.units[index];
        trace.push(TraceHit {
            card: unit.card,
            controller: unit.controller,
            hook_kind: HookKind::ProjectileHit { source },
        });
    }
}

fn hit<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    id: u16,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let spell = state
        .projectile
        .as_mut()
        .expect("projectile spell pending")
        .payload_mut();
    spell.finish_shot();
    let spell = *spell;
    let source = spell.card;
    let pattern = spell.pattern;
    let caster = spell.caster;
    trace_hit::<TRACE>(state, id, source, trace);
    if let ShotPattern::Ball { stage, first, left, .. } = pattern {
        let Some(ShotRule::Bounce {damage})=source.shot_rule() else {unreachable!()};
        let (sq, regions, _) = spell.impact(state).expect("offered Ball Lightning impact");
        let unit = &state.units[state.unit_index(id).expect("offered Ball Lightning target")];
        let impact = crate::ecs::geometry::locations(state, unit)
            .find(|&at| at.sq == sq && crate::ecs::geometry::regions_at(state, at) & regions != 0)
            .expect("target occupies its impact location");
        let next = state.projectile.as_mut().expect("projectile spell pending").payload_mut();
        next.origin = impact;
        next.direction = None;
        next.pattern = ShotPattern::Ball {
            stage: stage + 1,
            first,
            left: left || sq != first,
            bounced: Some(id),
            previous: spell.direction,
        };
        state.kill_credit.record(crate::ecs::credit::Cause::Magic, caster, None);
        resolve_damage::<TRACE, R>(state, source, [(id,damage[usize::from(stage)])], registry, trace);
        return;
    }
    if pattern == ShotPattern::Explode {
        use crate::ecs::geometry;
        let (sq, regions, _) = spell.impact(state).expect("offered Fireball impact");
        let unit = &state.units[state.unit_index(id).expect("offered Fireball target")];
        let impact = geometry::locations(state, unit)
            .find(|&at| at.sq == sq && geometry::regions_at(state, at) & regions != 0)
            .expect("target occupies its impact location");
        finish_frame(state);
        let ctx = EffectCtx {
            source_card: source, source_unit: caster, controller: spell.player,
            sq: impact.sq, region: impact.region, target_unit: None, target_sq: None,
        };
        crate::ecs::program::resolve_declared_damage::<TRACE, R>(
            state, ctx, spell.zone.and_then(FinalZone::physical), registry, trace,
        );
        return;
    }
    if matches!(pattern, ShotPattern::Ranged { .. }) {
        if let Some(shooter) = caster {
            if let Some(strike) = crate::engine::PreparedStrike::begin(state, shooter, id) {
                let steps = state.live_unit(shooter).map_or(0, |unit| {
                    crate::abilities_layer::trigger_sources(state, &unit).into_iter()
                        .filter(|card| card.steps_after_ranged_strike()).count()
                });
                state.projectile.as_mut().unwrap().payload_mut().post_strike_steps = steps;
                let strike = strike.ranged();
                if strike.has_modifiers() || crate::damage::redirect::has_replacements(state) {
                    use crate::damage::redirect::{After, Redirect};
                    Redirect::start::<TRACE, R>(
                        state, [strike.damage()], After::Projectile { source, strike: Some(strike) },
                        registry, trace,
                    );
                    return;
                }
                let damage = DamageBatch::for_strike(state, strike);
                advance_damage::<TRACE, R>(state, source, damage, registry, trace);
                return;
            }
        }
    } else if let ShotPattern::Drag(drag) = pattern {
        drag_hit::<TRACE, R>(state, spell, id, drag, registry, trace);
        return;
    } else if pattern == ShotPattern::Purify {
        if let Some(index) = state.unit_index(id).filter(|&index| !state.units[index].is_avatar) {
            if state.treats_as_evil(&state.units[index], spell.player) {
                crate::effects::banish_minion(state, id, false);
            } else {
                state.grant_ward_at(index);
            }
        }
    } else if let ShotPattern::Ability { damage, spell: from_spell, .. } = pattern {
        let cause = if from_spell {
            crate::ecs::credit::Cause::Magic
        } else {
            crate::ecs::credit::Cause::Ability
        };
        state.kill_credit.record(cause, caster, None);
        resolve_damage::<TRACE, R>(state, source, [(id, damage)], registry, trace);
        return;
    } else if let (ShotPattern::DisableAdjacent,Some(ShotRule::DisableAdjacent {damage})) = (pattern,source.shot_rule()) {
        let mut warded = false;
        if let Some((sq, regions, _)) = spell.impact(state) {
            let wrap = state.edges_connected();
            let adj = crate::grid::adjacent_area(sq, wrap);
            let player_bit = 1u8 << spell.player;
            let targets: Vec<usize> = state
                .units
                .iter()
                .enumerate()
                .filter(|(_, unit)| {
                    // An Avatar can't be disabled (Codex, Avatar Characteristics).
                    !unit.is_avatar
                        && !state.unit_cannot_be_modified(unit)
                        && crate::ecs::geometry::locations(state, unit).any(|loc| {
                            adj & bit(loc.sq) != 0
                                && crate::ecs::geometry::regions_at(state, loc) & regions != 0
                        })
                })
                .map(|(idx, _)| idx)
                .collect();
            // The projectile still meets the Ward that its impact removes.
            warded = state.live_unit(id).is_some_and(|unit| unit.ward);
            for idx in targets {
                let unit = &mut state.units[idx];
                unit.add_disable_until_start(player_bit);
                unit.ward = false;
                unit.stealth = false;
            }
            state.refresh_ongoing_effects();
        }
        state
            .kill_credit
            .record(crate::ecs::credit::Cause::Magic, caster, None);
        resolve_damage::<TRACE, R>(state, source, (!warded).then_some((id, damage)), registry, trace);
        return;
    } else {
        use crate::ecs::credit::Cause;
        let (cause, damage) = match (pattern, source.shot_rule(), source.shot_trigger()) {
            (ShotPattern::Volley, Some(ShotRule::Volley { damage, .. }), _) => (Cause::Magic, damage),
            (ShotPattern::DistinctDirections { .. }, _, Some(ShotTrigger::DistinctDirections { damage, .. })) => {
                (Cause::Ability, damage)
            }
            _ => unreachable!("a volley has a generated damage operand"),
        };
        state.kill_credit.record(cause, caster, None);
        resolve_damage::<TRACE, R>(state, source, [(id, damage)], registry, trace);
        return;
    }
    settle::<TRACE, R>(state, registry, trace);
}

/// Finish a drag shot and move along the squares it flew over to the hit unit.
fn drag_hit<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    spell: ProjectileFlow,
    id: u16,
    drag: Drag,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let mut squares = Vec::new();
    if let Some((at, _, _)) = spell.impact(state) {
        let vwrap = spell
            .caster
            .and_then(|id| state.unit_index(id))
            .is_some_and(|i| crate::catalog::minion_restrictions::projectile_wraps_vertical(state, &state.units[i]));
        let direction = spell.direction.expect("drag shot direction");
        for (sq, _) in flight_locations(state, spell.origin, direction, vwrap) {
            squares.push(sq);
            if sq == at {
                break;
            }
        }
    }
    // A hit hands the physical spell to the movement and its follow-up.
    // A miss still completes through the ordinary projectile path.
    finish_frame(state);
    if let Some(shooter) = spell.caster.and_then(|id| state.unit_index(id)) {
        let ctx = EffectCtx {
            source_card: spell.card,
            controller: spell.player,
            target_unit: Some(id),
            ..EffectCtx::from_unit(&state.units[shooter])
        };
        crate::catalog::forced_travel::drag::<TRACE, R>(state, ctx, &squares, drag, spell.zone, registry, trace);
    } else {
        spell.transfer_spell(state);
    }
}

/// A unit shoots a projectile that drags instead of damaging. `ctx.source_unit` is the shooter.
pub(crate) fn start_drag_shot(
    state: &mut GameState,
    ctx: EffectCtx,
    zone: Option<FinalZone>,
    drag: Drag,
) {
    install(
        state,
        ProjectileFlow {
            player: ctx.controller,
            zone,
            card: ctx.source_card,
            caster: ctx.source_unit,
            origin: Loc { sq: ctx.sq, region: ctx.region },
            choose_origin: ctx
                .source_unit
                .and_then(|id| state.unit_index(id))
                .is_some_and(|i| state.units[i].footprint.is_some()),
            pattern: ShotPattern::Drag(drag),
            direction: None,
            remaining: 1,
            piercing: None,
            post_strike_steps: 0,
            prevention: None,
        },
    );
}

/// Keep the shooter and the element through target selection and redirection.
/// Sacrificing a unit to a spell still deals damage from that spell.
pub(crate) fn ability_source(state: &GameState) -> Option<crate::damage::prevention::UnitSource> {
    let flow = state.projectile.as_ref()?.payload();
    let element = match flow.pattern {
        ShotPattern::Ability { spell: false, element, .. } => element,
        ShotPattern::Throw { .. } | ShotPattern::Purify => None,
        _ => return None,
    };
    Some(crate::damage::prevention::UnitSource::ability(flow.caster?, element))
}

fn resolve_damage<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    source: CardId,
    hits: impl IntoIterator<Item = (u16, i16)>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if crate::damage::redirect::has_replacements(state) {
        use crate::damage::redirect::{After, Redirect};
        Redirect::start::<TRACE, R>(
            state, hits, After::Projectile { source, strike: None }, registry, trace,
        );
        return;
    }
    let hits = hits.into_iter().map(|(id, amount)| crate::damage::redirect::Hit::direct(id, amount));
    let damage = DamageBatch::build_from(state, source, hits, None, ability_source(state));
    advance_damage::<TRACE, R>(state, source, damage, registry, trace);
}

pub(crate) fn after_redirect<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState, source: CardId, strike: Option<crate::engine::PreparedStrike>,
    hits: &[crate::damage::redirect::Hit], registry: &R, trace: &mut Vec<TraceHit>,
) {
    let damage = DamageBatch::build_from(state, source, hits.iter().copied(), strike, ability_source(state));
    advance_damage::<TRACE, R>(state, source, damage, registry, trace);
}

fn advance_damage<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    source: CardId,
    damage: DamageBatch,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let strike = damage.strike();
    let credit = ability_source(state).filter(|_| strike.is_none())
        .map(|unit| (crate::ecs::credit::Cause::Ability, unit.id()));
    if let Some(damage) = damage.advance(state, source, credit, |_, _| {}) {
        state.projectile.as_mut().unwrap().payload_mut().prevention = Some(damage);
        return;
    }
    let stretches = strike.map_or_else(Vec::new, |strike| strike.rack_triggers(state));
    if strike.is_some() && !state.minion_conditions.splash_after_strike.is_empty() {
        let hits = std::mem::take(&mut state.minion_conditions.splash_after_strike);
        let projectile = state.projectile.take().expect("ranged strike");
        let after = crate::catalog::area_effects::AfterStrike::Ranged(projectile, stretches);
        crate::damage::splash::resolve::<TRACE, R>(state, hits, after, registry, trace);
        return;
    }
    if strike.is_some() && crate::catalog::area_effects::interrupt::<TRACE>(state, trace) {
        let projectile = state.projectile.take().expect("ranged strike");
        crate::catalog::area_effects::suspend(state,
            crate::catalog::area_effects::AfterStrike::Ranged(projectile, stretches));
        return;
    }
    finish_impact::<TRACE, R>(state, stretches, registry, trace);
}

pub(crate) fn finish_impact<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    stretches: Vec<crate::catalog::rack::Stretch>,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if stretches.is_empty() {
        settle::<TRACE, R>(state, registry, trace);
    } else {
        // Rack choices precede the shot's follow-up, including Kite Archer's step.
        let projectile = Box::new(state.projectile.take().expect("finished ranged projectile"));
        crate::catalog::rack::settle_then_start::<TRACE, R>(
            state, stretches, crate::catalog::rack::AfterStrike::Ranged(projectile), registry, trace,
        );
    }
}

fn settle<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    if state.phase == Phase::Over {
        cancel(state);
        return;
    }
    check_state_based_with::<TRACE, R>(state, registry, trace);
    if state.death_flow.as_ref().is_some_and(|deaths| !deaths.has_caller())
        && let Some((id, flow)) = take_frame(state)
    {
        crate::resolution::death::suspend_caller(
            state,
            id,
            crate::resolution::death::Continuation::Projectile { id, flow },
        );
    }
}

fn take_frame(state: &mut GameState) -> Option<(FrameId, ProjectileFlow)> {
    let Projectile(mut driver) = state.projectile.take()?;
    let id = driver.top().expect("projectile frame");
    let (_, flow) = driver.finish_with_payload(id, ()).expect("projectile ready to settle");
    Some((id, flow))
}

pub(crate) fn resume_after_deaths<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    id: FrameId,
    flow: ProjectileFlow,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    let ids = state.frame_ids;
    assert!(state.projectile.is_none(), "projectile already pending");
    state.projectile = Some(Projectile(Box::new(Driver::restore_root(ids, id, flow))));
    resume::<TRACE, R>(state, registry, trace);
}

pub(crate) fn cancel(state: &mut GameState) {
    if let Some(projectile) = state.projectile.take() {
        projectile.payload().transfer_spell(state);
    }
}

fn finish_frame(state: &mut GameState) {
    if let Some(Projectile(mut driver)) = state.projectile.take() {
        let root = driver.top().expect("projectile frame");
        driver.finish(root, ()).expect("completed projectile");
    }
}

fn complete<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    spell: ProjectileFlow,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    finish_frame(state);
    spell.transfer_spell(state);
    if let Some(index) = spell.pattern.sacrifice().and_then(|id| state.unit_index(id)) {
        state.units[index].request_sacrifice();
        check_state_based_with::<TRACE, R>(state, registry, trace);
    }
}

pub(crate) fn resume<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    registry: &R,
    trace: &mut Vec<TraceHit>,
) {
    loop {
        if state.damage_redirect.is_some() {
            return;
        }
        if state.phase == Phase::Over {
            cancel(state);
            return;
        }
        let Some(projectile) = state.projectile.as_ref() else {
            return;
        };
        if projectile.decision().is_some() {
            return;
        }
        let spell = projectile.payload();
        if spell.prevention.is_some() {
            ask(state, spell);
            return;
        }
        if spell.choose_origin && spell.remaining > 0 {
            ask(state, spell);
            return;
        }
        if spell.remaining == 0 {
            if spell.follow_up_steps(state).next().is_some() {
                ask(state, spell);
            } else {
                complete::<TRACE, R>(state, spell, registry, trace);
            }
            return;
        }
        let Some(direction) = spell.direction else {
            ask(state, spell);
            return;
        };
        if spell.pattern.pierces() && spell.piercing.is_none() {
            state.projectile.as_mut().unwrap().payload_mut().piercing =
                Some(spell.piercing_flight(state, direction));
            continue;
        }
        if let Some(flight) = spell.piercing {
            if flight.next_square().is_some() {
                match spell.candidates(state).as_slice() {
                    [] => record_piercing_hit::<TRACE>(state, None, trace),
                    [unit] => record_piercing_hit::<TRACE>(state, Some(*unit), trace),
                    _ => {
                        ask(state, spell);
                        return;
                    }
                }
            } else if let (ShotPattern::PierceAll, Some(ShotRule::PierceAll {damage})) = (spell.pattern,spell.card.shot_rule()) {
                state
                    .projectile
                    .as_mut()
                    .unwrap()
                    .payload_mut()
                    .finish_shot();
                state
                    .kill_credit
                    .record(crate::ecs::credit::Cause::Magic, spell.caster, None);
                resolve_damage::<TRACE, R>(
                    state,
                    spell.card,
                    flight.hits.into_iter().flatten().map(|id| (id, damage)),
                    registry,
                    trace,
                );
                if state.death_flow.is_some() {
                    return;
                }
            } else if let ShotPattern::Throw { damage, artifact } = spell.pattern {
                state.projectile.as_mut().unwrap().payload_mut().finish_shot();
                let landing = spell.landing(state, direction);
                if let Some(thrown) = state.artifacts.iter_mut().find(|a| a.id == artifact) {
                    thrown.carried_by = None;
                    thrown.sq = landing.sq;
                    thrown.region = landing.region;
                }
                state.kill_credit.record(crate::ecs::credit::Cause::Ability, spell.caster, None);
                resolve_damage::<TRACE, R>(
                    state,
                    spell.card,
                    flight.hits.into_iter().flatten().map(|id| (id, damage)),
                    registry,
                    trace,
                );
                if state.death_flow.is_some() {
                    return;
                }
            } else if flight.next_damage == 3 {
                state
                    .projectile
                    .as_mut()
                    .unwrap()
                    .payload_mut()
                    .finish_shot();
            } else if flight
                .optional_damage(spell.card)
                .is_some_and(|(id, _)| state.unit_index(id).is_some())
            {
                ask(state, spell);
                return;
            } else {
                state
                    .projectile
                    .as_mut()
                    .unwrap()
                    .payload_mut()
                    .piercing
                    .as_mut()
                    .unwrap()
                    .next_damage += 1;
            }
            continue;
        }
        match spell.candidates(state).as_slice() {
            [] => {
                let current = state.projectile.as_mut().unwrap().payload_mut();
                // A missed Ball Lightning flies on out of the realm: it has no more impacts.
                if matches!(current.pattern, ShotPattern::Ball { .. }) {
                    current.remaining = 0;
                } else {
                    current.finish_shot();
                }
            }
            [unit] => {
                hit::<TRACE, R>(state, *unit, registry, trace);
                if state.death_flow.is_some() {
                    return;
                }
            }
            _ => {
                ask(state, spell);
                return;
            }
        }
    }
}
