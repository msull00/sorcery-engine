use crate::cards::Keywords;
use crate::sites::rules::ArtifactAbility;
use crate::state::{GameState, PlayerId, Unit};

pub(crate) fn healing_player(state: &GameState, unit: &Unit) -> Option<PlayerId> {
    crate::abilities_layer::has_active_rule(state, unit, |card| {
        crate::generated_cards::strike_damage_heals(card)
            || card.artifact_ability() == Some(ArtifactAbility::MirrorLifeLink)
    }).then_some(unit.controller)
}

/// Everyone a strike heals, once for each effect that says so.
pub(crate) fn healed_players(printed: Option<PlayerId>, next_strike: [u8; 2]) -> impl Iterator<Item = PlayerId> {
    printed.into_iter().chain([0, 1].into_iter().flat_map(move |player: PlayerId| {
        std::iter::repeat_n(player, usize::from(next_strike[usize::from(player)]))
    }))
}

pub(crate) fn bonus_against_unit(state: &GameState, source: &Unit, target: &Unit) -> i16 {
    state
        .active_equipment(source.id)
        .filter_map(|artifact| {
            let crate::generated_rule_permissions::StrikeRider::BonusPerTrait {
                amount,
                evil,
                bearer,
                caster,
                voidwalk,
                submerge,
                burrowing,
                frog,
            } = artifact.card.strike_rider()?;
            let keywords = state.unit_keywords(target);
            let traits = [
                evil && state.treats_as_evil(target, source.controller),
                bearer && state.realm.equipment_of(target.id).next().is_some(),
                caster
                    && (keywords.has(Keywords::SPELLCASTER)
                        || target.is_avatar && !target.silenced && !target.is_disabled()),
                voidwalk && keywords.has(Keywords::VOIDWALK),
                submerge && keywords.has(Keywords::SUBMERGE),
                burrowing && keywords.has(Keywords::BURROWING),
                frog && target.card.frog_token(),
            ];
            Some(amount.saturating_mul(traits.into_iter().filter(|&v| v).count() as i16))
        })
        .fold(0i16, i16::saturating_add)
}

/// Run once per declared strike after damage and healing, before deathrites.
/// The target is the unit struck, even if someone else received its damage.
pub(crate) fn finish(state: &mut GameState, source: u16, target: u16) {
    crate::catalog::minion_modifiers::on_strike_finish(state, source, target);
    crate::catalog::minion_conditions::on_strike_finish(state, source, target);
    crate::catalog::minion_drags::on_strike(state, source, target);
}
