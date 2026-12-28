//! Cast a sampled spell through the ordinary storyline, then pass the copy offer.
use crate::engine::CastDeclaration;
use crate::engine::OptionalEffect;
use std::sync::OnceLock;

use smallvec::SmallVec;

use crate::cards::{CardId, CardType};
use crate::ecs::{interrupt::Window, prompt::PromptFrame};
use crate::effects::{EffectCtx, ScriptRegistry, TraceHit};
use crate::engine::{Action, PromptReply, CastTarget, Spellcaster};
use crate::casting::permanent::{self as permanent_cast, PrivateSpell};
use crate::state::{GameState, Phase, PlayerId};
use crate::unit_magic::{FinalZone, MagicPayment, MagicRequest, PreparedMagic};

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
enum Decision {
    Caster,
    Spell(Spellcaster, CardId),
    Handoff,
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
struct Wish {
    ctx: EffectCtx,
    zone: FinalZone,
    revealed: Option<CardId>,
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ecs-replay", derive(serde::Serialize))]
pub(crate) struct Chaoswish {
    wishes: Vec<Wish>,
    prompt: Option<PromptFrame<Decision, Action>>,
}

impl Chaoswish {
    pub(crate) fn chooser(&self) -> Option<PlayerId> {
        self.prompt.as_ref().map(PromptFrame::chooser)
    }

    pub(crate) fn actions(&self, player: PlayerId, out: &mut Vec<Action>) {
        if let Some(prompt) = &self.prompt {
            out.extend_from_slice(prompt.choices(player));
        }
    }

    pub(crate) fn source_for(&self, seat: PlayerId, reply: Action) -> Option<CardId> {
        self.prompt.as_ref()?.choices(seat).contains(&reply).then_some(self.wish().ctx.source_card)
    }

    pub(crate) fn revealed(&self) -> Option<CardId> {
        self.wishes.last()?.revealed
    }

    fn wish(&self) -> Wish {
        *self.wishes.last().expect("pending Chaoswish")
    }
}

fn candidates(magic_only:bool) -> &'static [u16] {
    static SPELLS: OnceLock<Vec<u16>> = OnceLock::new();
    static MAGIC:OnceLock<Vec<u16>>=OnceLock::new();
    (if magic_only{&MAGIC}else{&SPELLS}).get_or_init(|| {
        crate::generated_cards::CARDS
            .iter()
            .filter(|card| {
                (!magic_only || card.card_type==CardType::Magic) && !card.is_token && !matches!(card.card_type, CardType::Avatar | CardType::Site)
            })
            .map(|card| card.id)
            .collect()
    })
}

fn offer_casters(state: &mut GameState, player: PlayerId) {
    let choices: SmallVec<[Action; 4]> = state
        .units
        .iter()
        .filter(|unit| !unit.marked_for_death && state.can_cast_spells(player, unit))
        .map(|unit| Spellcaster::Entity(unit.id))
        .chain(
            state
                .artifacts
                .iter()
                .filter(|artifact| {
                    permanent_cast::omphalos_elements(artifact.card) != 0
                        && state.artifact_controller(artifact) == Some(player)
                        && !state.artifact_silenced_by_acid_rain(artifact)
                })
                .map(|artifact| Spellcaster::Entity(artifact.id)),
        )
        .chain(
            state
                .sites
                .iter()
                .flatten()
                .filter(|site| crate::casting::site_spellcaster::site_caster_for(state, player, site.sq).is_some())
                .map(|site| Spellcaster::Site(site.sq)),
        )
        .map(|caster| Action::ChooseCaster { caster })
        .collect();
    if !choices.is_empty() {
        open(state, player, Decision::Caster, choices);
    }
}

fn open(
    state: &mut GameState,
    player: PlayerId,
    decision: Decision,
    choices: SmallVec<[Action; 4]>,
) {
    let prompt = PromptFrame::open(state, player, decision, choices);
    state.chaoswish.as_mut().expect("pending Chaoswish").prompt = Some(prompt);
}

pub(crate) fn start<const TRACE: bool>(
    state: &mut GameState,
    ctx: EffectCtx,
    zone: FinalZone,
    trace: &mut Vec<TraceHit>,
) {
    ctx.trace_native_cast::<TRACE>(trace, "chaoswish::respond");
    state.chaoswish.get_or_insert_default().wishes.push(Wish {
        ctx,
        zone,
        revealed: None,
    });
    offer_casters(state, ctx.controller);
}

pub(crate) fn sampled<R: ScriptRegistry>(
    state: &mut GameState,
    ctx: EffectCtx,
    caster: Spellcaster,
    card: CardId,
    registry: &R,
) {
    let pending = state
        .chaoswish
        .as_mut()
        .expect("random result belongs to Chaoswish");
    pending
        .wishes
        .last_mut()
        .expect("pending Chaoswish")
        .revealed = Some(card);
    if state.spell_prohibited(card) { return; }
    let player = ctx.controller;
    let mut choices = SmallVec::new();
    let add = |origin, target| choices.push(Action::ChooseCast { declaration: CastDeclaration::New { origin, target } });
    match (caster, card.def().card_type) {
        (Spellcaster::Entity(caster), CardType::Magic) => {
            let spell = PrivateSpell {
                caster,
                owner: player,
                card,
            };
            permanent_cast::magic_declarations(state, player, spell, MagicPayment::FreeCopy, registry, add);
        }
        (Spellcaster::Entity(caster), _) => {
            permanent_cast::offer_permanent_copy(state, player, card, caster, add);
        }
        (Spellcaster::Site(sq), CardType::Magic) => {
            crate::casting::site_spellcaster::offer_targets(state, player, card, sq, None, registry, add);
        }
        (Spellcaster::Site(_), _) => {}
    }
    if !choices.is_empty() {
        open(state, player, Decision::Spell(caster, card), choices);
    }
}

/// Wait for the sampled cast and its child decisions before handing off.
pub(crate) fn resume(state: &mut GameState) {
    let Some(pending) = &state.chaoswish else {
        return;
    };
    if pending.prompt.is_some()
        || state.phase == Phase::Over
        || state.death_flow.is_some()
        || state.second_wind.is_some()
        || state.blink.is_some()
        || state.projectile.is_some()
        || state.terraform.is_some()
        || state.trap_reactivation.is_some()
        || Window::pending(state).is_some()
    {
        return;
    }
    let ctx=pending.wish().ctx;
    let Some(crate::generated_rule_permissions::SpellSequence::RandomFreeCopyThenOffer{next_player,..})=ctx.source_card.spell_sequence() else{unreachable!("generated copy chain")};
    let next=if next_player{1-ctx.controller}else{ctx.controller};
    open(
        state,
        next,
        Decision::Handoff,
        smallvec::smallvec![
            Action::ChooseOptional { effect: OptionalEffect::CopySpell, accept: false },
            Action::ChooseOptional { effect: OptionalEffect::CopySpell, accept: true }
        ],
    );
}

pub(crate) fn respond<const TRACE: bool, R: ScriptRegistry>(
    state: &mut GameState,
    PromptReply { player, action, registry, trace }: PromptReply<'_, TRACE, R>,
) -> Result<(), &'static str> {
    let pending = state.chaoswish.as_ref().expect("pending Chaoswish");
    let prompt = pending.prompt.as_ref().expect("Chaoswish choice");
    if !prompt.choices(player).contains(&action) {
        return Err("illegal Chaoswish choice");
    }
    let wish = pending.wish();
    match (prompt.continuation(), action) {
        (Decision::Caster, Action::ChooseCaster { caster }) => {
            finish_prompt(state, player, action);
            let ctx = wish.ctx;
            let Some(crate::generated_rule_permissions::SpellSequence::RandomFreeCopyThenOffer{magic_only,..})=ctx.source_card.spell_sequence() else{unreachable!("generated copy chain")};
            let continuation = crate::random::Continuation::Chaoswish { ctx, caster };
            if let Some(outcome) =
                crate::random::determine(state, player, candidates(magic_only), continuation)
            {
                sampled(state, ctx, caster, CardId(outcome), registry);
            }
        }
        (
            Decision::Spell(Spellcaster::Entity(caster), card),
            Action::ChooseCast { declaration: CastDeclaration::New { origin, target } },
        ) if card.def().card_type == CardType::Magic => {
            let mut request =
                MagicRequest::from_cast_target(caster, target).ok_or("invalid copied Magic")?;
            request.origin = origin;
            if let Some(result) = crate::casting::costs::declare_copy::<TRACE, R>(
                state, player, action, card, caster, true, registry, trace,
            ) {
                return result;
            }
            let cast = PreparedMagic::prepare(state, player, card, request, MagicPayment::FreeCopy)?;
            cast.reserve_cemetery(state, player, registry)?;
            finish_prompt(state, player, action);
            cast.cast::<TRACE, R>(state, player, registry, trace);
        }
        (
            Decision::Spell(Spellcaster::Entity(caster), card),
            Action::ChooseCast { declaration: CastDeclaration::New { origin, target } },
        ) => {
            let cast =
                permanent_cast::quote_permanent_copy(state, player, card, caster, origin, target)?;
            finish_prompt(state, player, action);
            cast.cast::<TRACE, R>(state, registry, trace);
        }
        (
            Decision::Spell(Spellcaster::Site(sq), card),
            Action::ChooseCast { declaration: CastDeclaration::New { origin, target } },
        ) => {
            let at = origin
                .filter(|at| at.sq == sq)
                .ok_or("choose a site caster region")?;
            let CastTarget::Magic {
                target_sq,
                target_unit: None,
            } = target
            else {
                return Err("invalid copied site spell");
            };
            let site = crate::casting::site_spellcaster::validate(state, player, card, sq, at.region, registry)
                .ok_or("illegal site spellcaster")?;
            if !crate::casting::site_spellcaster::target_allowed(state, card, at, target_sq) {
                return Err("illegal spell target");
            }
            let ctx = EffectCtx {
                source_card: card,
                source_unit: None,
                controller: player,
                sq,
                region: at.region,
                target_unit: None,
                target_sq,
            };
            PreparedMagic::from_site(ctx, site, 0).copied().reserve_cemetery(state, player, registry)?;
            finish_prompt(state, player, action);
            crate::courts::record_spell_cast(state, player, card, None);
            crate::ecs::forms::cast::<TRACE, R>(
                state,
                player,
                crate::ecs::forms::Spell::Magic(
                    crate::unit_magic::PreparedMagic::from_site(ctx, site, 0).copied(),
                    player,
                ),
                registry,
                trace,
            );
        }
        (Decision::Handoff, Action::ChooseOptional { effect: OptionalEffect::CopySpell, accept: true }) => {
            finish_prompt(state, player, action);
            let top = state.chaoswish.as_mut().unwrap().wishes.last_mut().unwrap();
            top.ctx.controller = player;
            top.ctx.source_unit = None;
            top.revealed = None;
            offer_casters(state, player);
        }
        (Decision::Handoff, Action::ChooseOptional { effect: OptionalEffect::CopySpell, accept: false }) => {
            finish_prompt(state, player, action);
            let pending = state.chaoswish.as_mut().unwrap();
            pending.wishes.pop();
            if pending.wishes.is_empty() {
                state.chaoswish = None;
            }
            wish.zone.transfer(state);
        }
        _ => unreachable!("validated Chaoswish action"),
    }
    Ok(())
}

fn finish_prompt(state: &mut GameState, player: PlayerId, action: Action) {
    let mut prompt = state.chaoswish.as_mut().unwrap().prompt.take().unwrap();
    prompt
        .accept(player, &action)
        .expect("offered Chaoswish action");
    prompt.finish();
}

pub(crate) fn cancel(state: &mut GameState) {
    if let Some(pending) = state.chaoswish.take() {
        for wish in pending.wishes.into_iter().rev() {
            wish.zone.transfer(state);
        }
    }
}
