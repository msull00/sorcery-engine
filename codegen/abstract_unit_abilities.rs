use super::*;
use crate::declarations::{MinionPassiveSpec, UnitGenesisSpec};

pub(super) fn genesis(t: &mut Vec<Term>, spec: UnitGenesisSpec) -> bool {
    use UnitGenesisSpec::*;
    match spec {
        LoseLifePerEvilMinion {
            include_cemetery,
            per_minion,
        } => {
            t.push(read(Each, R::Type, Present).when("Evil minions controlled by each player"));
            if include_cemetery {
                t.push(
                    read(Each, R::Cemetery, Observe).when("Evil minions in each player's cemetery"),
                );
            }
            t.push(
                write(Each, R::Life, Add)
                    .n(-i32::from(per_minion))
                    .branch(Branch::PerItem),
            );
        }
        GainControlNearbyWardedMinions => t.extend([
            read(Each, R::Ward, Present)
                .at(Scope::Nearby)
                .when("minion"),
            write(Each, R::Control, Replace)
                .at(Scope::Nearby)
                .when("Warded minions become controlled by ability controller")
                .branch(Branch::PerItem),
        ]),
        MillSpellbook { count } => {
            t.extend([
                transfer(Controller, R::Spellbook, R::Cemetery, count as i32)
                    .at(Scope::Top)
                    .range(0, Some(count as i32)),
            ])
        }
        BounceMinionsHere { filter } => {
            let eligible = match filter {
                d::UnitFilterSpec::Evil => "Evil minion",
                d::UnitFilterSpec::Airborne => "Airborne minion",
            };
            t.extend([
                read(Each, R::Type, Present).at(Scope::Here).when(eligible),
                read(Each, R::Owner, Observe).at(Scope::Here).when(eligible),
                transfer(Each, R::Realm, R::Hand, 1)
                    .at(Scope::Here)
                    .branch(Branch::PerItem)
                    .when(eligible)
                    .when("returns to owner's hand"),
            ]);
        }
        KillOtherMinions => t.extend([
            write(Each, R::Existence, Remove)
                .at(Scope::Realm)
                .when("other minions"),
            emit(Each, E::Death)
                .when("other minions that die")
                .branch(Branch::Success),
        ]),
        DrawBottomSpellbook => {
            t.push(
                write(Controller, R::DeckOrder, Reorder).when("bottom spell moved to top for draw"),
            );
            t.extend(draw(Controller, 1).map(|term| term.when("bottommost spell")));
        }
        DamageOtherUnits { area, amount } => {
            let scope = match area {
                d::UnitAreaSpec::Here => Scope::Here,
                d::UnitAreaSpec::Nearby => Scope::Nearby,
            };
            t.extend(
                damage(Each, amount.into())
                    .map(|term| term.at(scope).when("other units").branch(Branch::PerItem)),
            );
        }
        CoverNearbySitesWithSilencingSnow => {
            t.push(
                write(Location, R::Abilities, Clear)
                    .at(Scope::Nearby)
                    .when("silencing snow covers sites")
                    .until(Lifetime::NextTurn)
                    .layer(Layer::Ability),
            );
        }
        SummonTokenEachAdjacentSite { token } => {
            t.push(
                read(Location, R::Site, Present)
                    .at(Scope::Adjacent)
                    .when("non-Rubble site"),
            );

            t.extend(summon(Each).map(|term| {
                term.at(Scope::Adjacent)
                    .branch(Branch::PerItem)
                    .when(format!("{token:?} token"))
            }));
        }
        SummonTokenHere { token, count } => {
            t.extend(summon(Each).map(|term| {
                term.n(count)
                    .at(Scope::Here)
                    .when(format!("{token:?} tokens"))
            }));
        }
        WardHereSite => t.push(
            write(Location, R::Ward, Set)
                .at(Scope::Here)
                .when("non-Rubble site"),
        ),
        TeleportAllDragonsHere => {
            t.push(read(Each, R::Type, Present).when("Dragon minion"));
            t.extend(relocate(
                Each,
                Scope::AtDestination,
                "Dragons teleport to source location",
            ));
        }
        FallAsleep => t.extend([
            write(Source, R::Disabled, Set)
                .until(Lifetime::Continuous)
                .when("asleep until hurt"),
            listen(Source, E::Damage).when("actual damage while asleep"),
            write(Source, R::Disabled, Clear).when("remove sleep's contribution"),
        ]),
        StrikeEachEnemyHere => t.extend([
            read(Source, R::Power, Observe),
            emit(Enemy, E::Strike)
                .at(Scope::Here)
                .when("each enemy while source remains available")
                .branch(Branch::PerItem),
        ]),
    }
    true
}

fn relocate(role: Role, scope: Scope, condition: &str) -> [Term; 2] {
    [write(role, R::Location, Replace), emit(role, E::Move)]
        .map(|term| term.at(scope).when(condition))
}

pub(super) fn passive(t: &mut Vec<Term>, key: &str, spec: MinionPassiveSpec) -> bool {
    use MinionPassiveSpec::*;
    match spec {
        RestrictSelf(direction) => {
            let scope = match direction {
                crate::declarations::Direction::Forward => Scope::Forward,
                crate::declarations::Direction::Horizontal => Scope::Horizontal,
            };
            t.push(
                write(Source, R::SelfMovement, Prevent)
                    .at(scope)
                    .when("voluntary movement outside allowed direction")
                    .until(Lifetime::Continuous)
                    .layer(Layer::Restriction),
            );
        }

        FreeSidewaysMovement | FreeUnoccupiedLandMovement | FreeWaterMovement => {
            let condition = match spec {
                FreeSidewaysMovement => "horizontal movement",
                FreeUnoccupiedLandMovement => "between land sites unoccupied by other units",
                FreeWaterMovement => "between water locations",
                _ => unreachable!(),
            };
            t.push(
                write(Source, R::SelfMovement, Grant)
                    .until(Lifetime::Continuous)
                    .when(condition)
                    .when("free qualifying movement"),
            );
        }
        LifeCompareCastDiscount {
            discount,
            more_life,
        } => {
            t.extend([
                read(Controller, R::Life, Observe),
                read(Opponent, R::Life, Observe),
                write(Source, R::CastCost, Add)
                    .n(-i32::from(discount))
                    .when(if more_life {
                        "controller has more life than each opponent"
                    } else {
                        "controller has less life than each opponent"
                    }),
            ]);
        }
        ImmuneToImmobilizeAndDisable => t.extend([R::SelfMovement, R::Disabled].map(|r| {
            write(Source, r, Prevent)
                .when("prevent immobilize or disable")
                .layer(Layer::Restriction)
                .until(Lifetime::Continuous)
        })),
        ChargeIfDeadSqueakers => t.extend([
            read(Each, R::Cemetery, Observe).when("contains Squeakers"),
            write(Source, R::Keyword, Grant)
                .when("Charge while there are dead Squeakers")
                .until(Lifetime::Continuous)
                .layer(Layer::Ability),
        ]),
        GenesisSummonAndBlockProjectiles if key.starts_with("Genesis/") => {
            t.extend(
                summon(Each).map(|term| term.n(2).at(Scope::Here).when("Foot Soldier tokens")),
            );
        }
        GenesisSummonAndBlockProjectiles => t.push(
            write(Enemy, R::Attack, Prevent)
                .at(Scope::Here)
                .when("projectile passage")
                .until(Lifetime::Continuous)
                .layer(Layer::Restriction),
        ),
        CastAnySiteWithoutEnemies => t.extend([
            read(Location, R::Site, Present),
            read(Enemy, R::Location, Absent).at(Scope::AtDestination),
            write(Source, R::Location, Grant).when("alternative cast destination"),
        ]),
        CastAlliedSiteWithEnemy => t.extend([
            read(Location, R::Site, Present).when("allied"),
            read(Enemy, R::Location, Present).at(Scope::AtDestination),
            write(Source, R::Location, Prevent)
                .when("cast destination without allied site occupied by enemy"),
        ]),
        FloodOccupiedSite => t.extend([
            read(Source, R::Location, Observe),
            write(Location, R::Water, Set)
                .at(Scope::Here)
                .until(Lifetime::Continuous)
                .when("occupied site floods while ability applies"),
        ]),
        DestroyWhenStruck => t.extend([
            listen(Source, E::Strike).when("recipient"),
            write(Source, R::Existence, Remove).when("destroy when struck"),
            emit(Source, E::Destroy).branch(Branch::Success),
        ]),
        UntapAfterStrikingUndead => t.extend([
            listen(Source, E::Strike).when("source strikes Undead"),
            read(Selected, R::Type, Present).when("Undead recipient"),
            write(Source, R::Tapped, Clear).when("if eligible to untap"),
        ]),
        HealNearbyAlliesSurvivingDamage => t.extend([
            listen(Ally, E::Damage)
                .at(Scope::Nearby)
                .when("qualifying minion survives"),
            write(Ally, R::Damage, Clear)
                .at(Scope::Nearby)
                .when("qualifying minion survives"),
        ]),
        OpponentTurnPowerBonus { bonus } => t.push(
            write(Source, R::Power, Add)
                .n(bonus)
                .when("enemy turn")
                .until(Lifetime::Continuous)
                .layer(Layer::Power),
        ),
        PowerPerDeadBeast { per_beast } => t.extend([
            read(Controller, R::Cemetery, Observe).when("dead Beasts"),
            write(Source, R::Power, Add)
                .n(per_beast)
                .branch(Branch::PerItem)
                .until(Lifetime::Continuous)
                .layer(Layer::Power),
        ]),
        ImmuneToBanishDestroyModify => {
            t.extend([R::Banished, R::Existence, R::Abilities].map(|r| {
                write(Source, r, Prevent)
                    .when("prevent banishing, destruction, or modification as applicable")
                    .until(Lifetime::Continuous)
                    .layer(Layer::Restriction)
            }))
        }
        SummonToAnySite => t.extend([
            read(Location, R::Site, Present),
            write(Source, R::Location, Grant).when("summon placement on any site"),
        ]),
        AirborneWhileWarded => t.extend([
            read(Source, R::Ward, Present),
            write(Source, R::Keyword, Grant)
                .when("Airborne while Warded")
                .until(Lifetime::Continuous)
                .layer(Layer::Ability),
        ]),
        DisableAdjacentRestingMinions => t.push(
            write(Each, R::Disabled, Set)
                .at(Scope::Adjacent)
                .when("other resting minions")
                .until(Lifetime::Continuous)
                .layer(Layer::Restriction),
        ),
        UntapOnFirstFightEachTurn => t.extend([
            listen(Source, E::Attack).when("first fight involving source, including defense"),
            read(Source, R::Activation, Absent).when("first fight this turn"),
            write(Source, R::Activation, Set)
                .until(Lifetime::Turn)
                .when("first fight this turn"),
            write(Source, R::Tapped, Clear).when("first fight this turn and eligible to untap"),
        ]),
        AttackExcessDamageToSite => t.extend([
            listen(Source, E::Attack).when("attacking"),
            read(Source, R::Power, Observe),
            read(Selected, R::Health, Observe).when("recipient of assigned attack damage"),
            emit(Location, E::Damage)
                .at(Scope::Here)
                .range(0, None)
                .when("excess attack damage to attacked site"),
        ]),
        LoseStealthOnMove => t.extend([listen(Source, E::Move), write(Source, R::Stealth, Clear)]),
        GainStealthOnVoidEntry => t.extend([
            listen(Source, E::Entry).when("entered void"),
            write(Source, R::Stealth, Set).when("entered void"),
        ]),
        KillEnemiesOnVoidEntry => t.extend([
            listen(Source, E::Entry).when("entered void"),
            write(Enemy, R::Existence, Remove)
                .at(Scope::Here)
                .when("enemies at void destination"),
            emit(Enemy, E::Death)
                .at(Scope::Here)
                .branch(Branch::Success),
        ]),
        DrawOnFirstCornerEntry => {
            t.extend([
                listen(Source, E::Entry).when("first arrival at that corner of realm"),
                read(Source, R::Activation, Absent).when("this corner has not been visited"),
                write(Source, R::Activation, Set)
                    .until(Lifetime::Permanent)
                    .when("record visit to this corner"),
                choice(Controller).branch(Branch::Optional),
            ]);
            for deck in [R::Atlas, R::Spellbook] {
                t.push(
                    transfer(Controller, deck, R::Hand, 1)
                        .branch(Branch::Alternative)
                        .branch(Branch::Optional),
                );
            }
            t.extend([
                Term::new(Controller, Op::Hidden).branch(Branch::Optional),
                emit(Controller, E::Draw).n(1).branch(Branch::Optional),
            ]);
        }
        ActivateDiscardFireBlast { damage: n } => {
            t.extend([
                read(Source, R::Activation, Absent).when("own turn"),
                choice(Controller).at(Scope::Adjacent),
                transfer(Controller, R::Hand, R::Cemetery, 1).when("Fire card discarded"),
                write(Source, R::Activation, Set).until(Lifetime::Turn),
            ]);
            t.extend(damage(Each, i32::from(n)).map(|term| {
                term.at(Scope::Adjacent)
                    .when("units at chosen location in source region")
            }));
        }
    }
    true
}

pub(super) fn activated(t: &mut Vec<Term>, spec: d::UnitActivatedSpec) -> bool {
    use d::UnitActivatedEffectSpec::*;
    let pay = |n: u8| {
        [
            read(Controller, R::Mana, AtLeast).n(n),
            write(Controller, R::Mana, Spend).n(n),
        ]
    };
    if spec.once_per_turn {
        record_turn_activation(t);
    }
    if matches!(
        spec.effect,
        TapDragAdjacent { .. }
            | FireSitesAreFireballsThisTurn
            | TapBanishDeadFireMinionsShootProjectile
            | TapTeleportToBurrowTappedMinion
            | TapCardinalMoveAndStrikeUntapped { .. }
            | TapBanishDeadMinionDamageLocation { .. }
            | TapFacingGrid { .. }
    ) {
        t.extend([
            read(Source, R::Tapped, Absent),
            read(Source, R::Disabled, Absent),
            read(Source, R::Keyword, Observe).when("Charge if non-avatar entered this turn"),
            write(Source, R::Tapped, Set),
        ]);
    }
    match spec.effect {
        LureAdjacentEnemy { damage: n, heal } => {
            select(t, Enemy);
            t.extend(
                forced_step(Enemy)
                    .map(|term| term.when("adjacent enemy minion steps toward source")),
            );
            t.extend(
                damage(Enemy, n.into())
                    .map(|term| term.at(Scope::AtDestination).branch(Branch::OnArrival)),
            );
            t.push(
                write(Controller, R::Damage, Clear)
                    .n(heal)
                    .branch(Branch::OnArrival)
                    .when("heal controller's avatar"),
            );
        }
        BreakStealthDestroyNearby {
            artifacts,
            disabled_minions,
        } => {
            t.push(write(Source, R::Stealth, Clear));
            if artifacts {
                t.push(
                    write(Each, R::Existence, Remove)
                        .at(Scope::Nearby)
                        .when("destroy nearby artifacts"),
                );
            }
            if disabled_minions {
                t.push(
                    read(Each, R::Disabled, Present)
                        .at(Scope::Nearby)
                        .when("minions"),
                );
                t.push(
                    write(Each, R::Existence, Remove)
                        .at(Scope::Nearby)
                        .when("destroy nearby disabled minions"),
                );
            }
        }
        BreakStealthDisableNearby { other } => {
            t.push(write(Source, R::Stealth, Clear));
            t.push(
                write(Each, R::Disabled, Set)
                    .at(Scope::Nearby)
                    .until(Lifetime::NextTurn)
                    .when(if other { "other minions" } else { "minions" }),
            );
        }
        TapDragAdjacent { may_strike } => {
            select(t, Selected);
            t.extend(
                forced_step(Selected)
                    .map(|term| term.when("drag from adjacent location toward source")),
            );
            if may_strike {
                t.extend([
                    choice(Controller)
                        .branch(Branch::Optional)
                        .branch(Branch::OnArrival),
                    emit(Selected, E::Strike)
                        .branch(Branch::Optional)
                        .branch(Branch::OnArrival)
                        .when("source strikes dragged unit"),
                ]);
            }
        }
        FireSitesAreFireballsThisTurn => t.extend([
            read(Controller, R::Hand, Observe).when("fire sites"),
            write(Controller, R::Form, Grant)
                .until(Lifetime::Turn)
                .when("fire sites in hand may also be cast as Fireball"),
        ]),
        EncaseNearbyMinionInIce {
            mana_cost,
            air_threshold,
            water_threshold,
        } => {
            t.extend([
                read(Controller, R::Threshold, AtLeast)
                    .n(air_threshold)
                    .when("Air"),
                read(Controller, R::Threshold, AtLeast)
                    .n(water_threshold)
                    .when("Water"),
                choice(Controller).at(Scope::Nearby),
                read(Selected, R::Type, Present).when("nearby minion"),
            ]);
            t.extend(pay(mana_cost));
            t.extend(
                [
                    write(Selected, R::Disabled, Set),
                    write(Selected, R::Damage, Prevent),
                ]
                .map(|term| {
                    term.at(Scope::Nearby)
                        .until(Lifetime::NextTurn)
                        .when("encased in ice")
                }),
            );
        }
        TapBanishDeadFireMinionsShootProjectile => {
            t.extend([
                choice(Controller).when("cardinal direction"),
                read(Controller, R::Cemetery, Observe).when("fire minions"),
                read(Controller, R::Threshold, Observe)
                    .when("printed fire thresholds of banished minions"),
                transfer(Controller, R::Cemetery, R::Banished, 1)
                    .branch(Branch::PerItem)
                    .when("all fire minions"),
                read(Selected, R::Location, Present)
                    .at(Scope::AlongPath)
                    .when("first eligible projectile impact in source region"),
                emit(Selected, E::Damage)
                    .at(Scope::AlongPath)
                    .range(1, Some(i16::MAX.into()))
                    .when("fire projectile, sum of printed fire thresholds after saturation"),
                write(Selected, R::Damage, Add)
                    .at(Scope::AlongPath)
                    .range(0, None),
            ]);
        }
        TapTeleportToBurrowTappedMinion => {
            select(t, Selected);
            t.extend([
                read(Selected, R::Tapped, Present).when("minion"),
                read(Selected, R::Location, Observe),
            ]);
            t.extend(relocate(
                Source,
                Scope::AtDestination,
                "teleport to surface of selected minion's square",
            ));
            t.push(write(Selected, R::Region, Replace).when("burrow tapped selected minion"));
        }
        PullNearbyEnemyAndTap => {
            select(t, Enemy);
            t.extend(
                [
                    Term::new(Enemy, Op::ForceStep).n(1),
                    write(Enemy, R::Location, Replace).at(Scope::Adjacent),
                    emit(Enemy, E::Move),
                ]
                .map(|term| term.when("nearby enemy steps toward source")),
            );
            t.push(write(Enemy, R::Tapped, Set).when("if eligible to tap"));
        }
        TapCardinalMoveAndStrikeUntapped { steps } => {
            t.push(choice(Controller).when("cardinal path"));
            t.extend(
                relocate(
                    Source,
                    Scope::AlongPath,
                    "each step on chosen cardinal path",
                )
                .map(|term| term.range(0, Some(steps.into())).branch(Branch::PerItem)),
            );
            t.extend([
                read(Each, R::Tapped, Absent)
                    .at(Scope::AlongPath)
                    .when("other units sharing arrival location"),
                emit(Each, E::Strike)
                    .at(Scope::AlongPath)
                    .branch(Branch::OnArrival)
                    .branch(Branch::PerItem),
            ]);
        }
        PayManaDrawSpell { mana_cost, count } => {
            t.extend(pay(mana_cost));
            t.extend(draw(Controller, count as i32));
        }
        PayManaGainTempPower { mana_cost, bonus } => {
            t.extend(pay(mana_cost));
            t.push(write(Source, R::Power, Add).n(bonus).until(Lifetime::Turn));
        }
        UntapAlliedMinion => {
            select(t, Ally);
            t.push(write(Ally, R::Tapped, Clear).when("eligible allied minion"));
        }
        SacrificeUntapAdjacentEvilAlly => {
            t.extend([
                choice(Controller).at(Scope::Adjacent),
                emit(Source, E::Sacrifice),
                write(Source, R::Existence, Remove).when("sacrificed"),
                write(Ally, R::Tapped, Clear)
                    .at(Scope::Adjacent)
                    .when("eligible Evil ally"),
            ]);
        }
        AcquireLanceToken => t.extend([
            write(Each, R::Existence, Create).when("conjure Lance artifact token"),
            write(Source, R::Equipment, Grant).when("carry Lance token"),
            emit(Each, E::Genesis)
                .branch(Branch::Success)
                .when("token conjured"),
        ]),
        BanishDocumentOrCemeteryMagic => t.extend([
            choice(Controller),
            transfer(Selected, R::Realm, R::Banished, 1)
                .branch(Branch::Alternative)
                .when("Document artifact"),
            transfer(Owner, R::Cemetery, R::Banished, 1)
                .branch(Branch::Alternative)
                .when("Magic from either cemetery"),
        ]),
        BanishDeadMinionPeekTopSpell => t.extend([
            choice(Controller),
            transfer(Owner, R::Cemetery, R::Banished, 1).when("dead minion from either cemetery"),
            read(Controller, R::Spellbook, Observe)
                .at(Scope::Top)
                .branch(Branch::Success),
            Term::new(Controller, Op::Hidden).branch(Branch::Success),
            write(Controller, R::DeckOrder, Reorder)
                .branch(Branch::Success)
                .branch(Branch::Optional)
                .when("put viewed spell at bottom"),
        ]),
        DiscardWaterSiteUntapSelf => t.extend([
            choice(Controller).when("water site from hand"),
            transfer(Controller, R::Hand, R::Cemetery, 1).when("water site"),
            write(Source, R::Tapped, Clear)
                .branch(Branch::Success)
                .when("if eligible to untap"),
        ]),
        DiscardSpellDamageRandomOtherHere { damage: n } => {
            t.push(choice(Controller).when("spell from hand"));
            t.push(transfer(Controller, R::Hand, R::Cemetery, 1).when("chosen non-site spell"));
            random(t);
            t.extend(damage(Selected, n.into()).map(|term| {
                term.at(Scope::Here)
                    .when("one random other unit at source location")
            }));
        }
        TapBanishDeadMinionDamageLocation { range, damage: n } => {
            t.extend([
                choice(Controller).when(format!("location up to {range} steps away")),
                choice(Controller).when("dead minion in an accessible cemetery"),
                transfer(Owner, R::Cemetery, R::Banished, 1).when("chosen dead minion"),
                read(Location, R::Ward, Observe).at(Scope::AtDestination),
                write(Location, R::Ward, Clear).at(Scope::AtDestination)
                    .when("hostile Ward replaces the effect").branch(Branch::Alternative),
            ]);
            t.extend(damage(Each, n.into()).map(|term| {
                term.at(Scope::AtDestination)
                    .branch(Branch::PerItem)
                    .when("units at chosen location in source region")
            }));
        }
        TapFacingGrid { grid } => avatar::grid_damage(
            t,
            grid,
            "relative to controller, source region",
        ),
        TapNearbyEnemySkipUntap => {
            select(t, Enemy);
            t.extend([
                write(Enemy, R::Tapped, Set)
                    .at(Scope::Nearby)
                    .when("enemy minion"),
                write(Enemy, R::SkipUntap, Set)
                    .at(Scope::Nearby)
                    .until(Lifetime::NextUntap),
            ]);
        }
        TeleportNearbyAndTapOthers => {
            t.push(choice(Controller).at(Scope::Nearby));
            t.extend(relocate(
                Source,
                Scope::Nearby,
                "nearby location in source region",
            ));
            t.push(
                write(Each, R::Tapped, Set)
                    .at(Scope::AtDestination)
                    .branch(Branch::OnArrival)
                    .branch(Branch::PerItem)
                    .when("other untapped units sharing arrival location"),
            );
        }
        FlyToWoundedMinion => {
            t.extend([
                choice(Controller),
                read(Selected, R::Damage, AtLeast)
                    .n(1)
                    .when("wounded minion"),
                read(Selected, R::Location, Observe),
                read(Selected, R::Region, Observe),
            ]);
            t.extend(relocate(
                Source,
                Scope::AtDestination,
                "fly to selected wounded minion",
            ));
        }
    }
    true
}

pub(super) fn rules(t: &mut Vec<Term>, rule: crate::catalog::minion_rule::ops::MinionRule) -> bool {
    use crate::catalog::minion_rule::ops::MinionRule::*;
    match rule {
        GiantsBanishKills { power } => t.extend([
            read(Ally, R::Type, Present).when("Giant"),
            listen(Selected, E::Death).when("minion dies with an allied Giant credited"),
            write(Ally, R::Power, Add)
                .n(power)
                .until(Lifetime::Permanent)
                .when("credited Giant gains power for the death"),
            transfer(Selected, R::Realm, R::Banished, 1)
                .layer(Layer::Replacement)
                .when(
                    "nontoken minion dies with allied Giant credited; replace cemetery destination",
                ),
        ]),
        NearbyNonStrikeDamage { factor } => t.extend([
            read(Each, R::Damage, Observe)
                .at(Scope::Nearby)
                .when("non-strike incoming damage"),
            write(Each, R::Damage, Multiply)
                .n(factor)
                .at(Scope::Nearby)
                .when("non-strike incoming damage")
                .layer(Layer::Replacement),
        ]),
        ProtectionFromOrdinary => t.extend([
            read(Any, R::Type, Present).when("Ordinary source"),
            write(Source, R::Targetable, Prevent)
                .layer(Layer::Restriction)
                .when("explicit target of an Ordinary source"),
            write(Source, R::Damage, Prevent)
                .layer(Layer::Replacement)
                .when("damage from Ordinary source"),
        ]),
        ManaPerNearbyEnemyAvatar { amount } => t.extend([
            read(Enemy, R::Location, Observe)
                .at(Scope::Nearby)
                .when("enemy non-void avatar"),
            write(Controller, R::Mana, Add)
                .n(amount)
                .branch(Branch::PerItem)
                .when("bonus available mana for each nearby enemy avatar"),
        ]),
        ProtectAlliesFromSites { nearby } => t.extend(site_protection(
            Ally, if nearby { Scope::Nearby } else { Scope::Here },
        )),
        WrapMovement {
            horizontal,
            allies_here,
        } => t.push(
            write(
                if allies_here { Ally } else { Source },
                R::SelfMovement,
                Grant,
            )
            .at(if allies_here {
                Scope::Here
            } else {
                Scope::Realm
            })
            .until(Lifetime::Continuous)
            .when(if horizontal {
                "east and west edges connect"
            } else {
                "north and south edges connect"
            }),
        ),
        EnforceOwnerControl => t.extend([
            read(Each, R::Owner, Observe)
                .at(Scope::Realm)
                .when("units, sites, auras and monuments"),
            write(Each, R::Control, Replace)
                .at(Scope::Realm)
                .until(Lifetime::Continuous)
                .layer(Layer::Control)
                .when("units, sites, auras and monuments return to owner control"),
        ]),
        KillKillersOtherAllies { nearby } => {
            let area = if nearby { Scope::Nearby } else { Scope::Here };
            t.extend([
                listen(Source, E::Death).when("source dies with a credited killer"),
                read(Selected, R::Control, Observe).when("credited killer's controller"),
                write(Each, R::Existence, Remove)
                    .at(area)
                    .when("other minions allied with and near the killer"),
                emit(Each, E::Death)
                    .at(area)
                    .branch(Branch::Success)
                    .when("eligible minions die"),
            ]);
        }
        LeaveToken { token, on_damage, on_move } => {
            let name = token.name();
            if on_damage {
                t.push(listen(Source, E::Damage).when("takes damage"));
                t.extend(summon(Each).map(|term| {
                    term.at(Scope::Here)
                        .when(format!("{name} at source's location after damage"))
                }));
            }
            if on_move {
                t.push(listen(Source, E::Move).when("square or region actually changes"));
                t.extend(summon(Each).map(|term| {
                    term.at(Scope::Here)
                        .when(format!("{name} at location just departed"))
                }));
            }
        }
        UntapOnFirstDamage => t.extend([
            listen(Source, E::Damage).when("first actual damage this turn"),
            read(Source, R::Activation, Absent).when("first damage this turn"),
            write(Source, R::Activation, Set)
                .until(Lifetime::Turn)
                .when("first damage this turn"),
            write(Source, R::Tapped, Clear).when("first damage this turn, if eligible"),
        ]),
        DiscardOnAvatarStrike { count } => t.extend([
            listen(Source, E::Strike).when("strikes an avatar"),
            Term::new(Selected, Op::Rng).branch(Branch::PerItem),
            transfer(Selected, R::Hand, R::Cemetery, count.into())
                .range(0, Some(count.into()))
                .when("random cards from struck avatar controller's hand"),
        ]),
        CastMinionsHere => t.extend([
            read(Location, R::Site, Present)
                .at(Scope::Here)
                .when("source outside void on non-Rubble site"),
            write(Ally, R::Location, Grant)
                .at(Scope::Here)
                .until(Lifetime::Continuous)
                .when("cast allied minions here"),
        ]),
        AttackSubsurfaceNearby => t.push(
            write(Location, R::Attack, Grant)
                .at(Scope::Nearby)
                .when("attack subsurface sites while enabled")
                .until(Lifetime::Continuous),
        ),
        WrapVerticalShots => t.push(
            write(Source, R::Attack, Grant)
                .at(Scope::AlongPath)
                .when("vertical projectiles wrap north and south edges")
                .until(Lifetime::Continuous),
        ),
        BlockAlliedEntry => t.extend([R::Movement, R::Location].map(|resource| {
            write(Ally, resource, Prevent)
                .at(Scope::Here)
                .when("other allies entering by movement, or controller casting here")
                .layer(Layer::Restriction)
        })),
        PreventNearbyAttacks { minions, locations } => {
            if minions {
                t.push(
                    write(Each, R::Attack, Prevent)
                        .at(Scope::Nearby)
                        .when("nearby minions")
                        .layer(Layer::Restriction),
                );
            }
            if locations {
                t.push(
                    write(Location, R::Attack, Prevent)
                        .at(Scope::Nearby)
                        .when("nearby locations")
                        .layer(Layer::Restriction),
                );
            }
        }
        DamageOnDeparture { amount } => {
            t.push(listen(Source, E::Move).when("departs location"));
            t.extend(damage(Each, amount.into()).map(|term| {
                term.at(Scope::Here)
                    .when("other units at departed location")
            }));
        }
        GainDeadMinionPower => t.extend([
            listen(Each, E::Death)
                .at(Scope::Nearby)
                .when("other minion near source"),
            read(Each, R::Power, Observe)
                .at(Scope::Nearby)
                .when("dying minion's power"),
            write(Source, R::Power, Add)
                .until(Lifetime::Permanent)
                .range(0, Some(i8::MAX.into()))
                .when("gain dying minion's positive power subject to saturation"),
        ]),
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leave_token_projects_only_the_declared_event_and_its_own_clause() {
        let other = "Untaps at the end of your turn.";
        for (event, token, signal) in [
            ("takes damage", "Foot Soldier", E::Damage),
            ("moves", "Skeleton", E::Move),
        ] {
            let line = format!("Whenever this minion {event}, it leaves a {token} token behind.");
            for text in [format!("{other}\n{line}"), format!("{line}\n\n{other}")] {
                let card: Card = serde_json::from_value(serde_json::json!({
                    "name": "Fixture", "type": "Minion", "text": text, "keywords": {}, "script": {}
                })).unwrap();
                let mut terms = Vec::new();
                let slots = crate::catalog::instructions(&card);
                let project = |terms: &mut Vec<Term>, clause| {
                    super::super::project(terms, RuleInput::fixture(&card, &slots, clause, "Trigger/0", "minion_rule"))
                };
                assert_eq!(project(&mut terms, other), None);
                assert!(terms.is_empty());
                assert_eq!(project(&mut terms, &line), Some(true));
                assert_eq!(terms.len(), 4);
                assert_eq!(terms[0].op, Op::Listen(signal));
                assert!(terms[1..].iter().all(|term| term.conditions.iter().any(|c| c.contains(token))));
            }
        }
    }

    #[test]
    fn typed_genesis_quantities_change_projected_damage() {
        for amount in [1, 4] {
            let mut terms = vec![];
            assert!(genesis(
                &mut terms,
                UnitGenesisSpec::DamageOtherUnits {
                    area: d::UnitAreaSpec::Nearby,
                    amount,
                }
            ));
            assert!(terms.iter().any(|term| term.op == Op::Emit(E::Damage)
                && term.scope == Scope::Nearby
                && term.quantity
                    == Some(Bounds {
                        min: i32::from(amount),
                        max: Some(amount.into())
                    })));
        }
    }

    #[test]
    fn typed_ice_preserves_thresholds_and_damage_prevention() {
        let mut terms = vec![];
        assert!(activated(
            &mut terms,
            d::UnitActivatedSpec {
                once_per_turn: true,
                effect: d::UnitActivatedEffectSpec::EncaseNearbyMinionInIce {
                    mana_cost: 3,
                    air_threshold: 4,
                    water_threshold: 2,
                },
            }
        ));
        assert!(terms.contains(&read(Controller, R::Threshold, AtLeast).n(4).when("Air")));
        assert!(terms.contains(&read(Controller, R::Threshold, AtLeast).n(2).when("Water")));
        assert!(terms.contains(&write(Controller, R::Mana, Spend).n(3)));
        assert!(
            terms.contains(
                &write(Selected, R::Damage, Prevent)
                    .at(Scope::Nearby)
                    .until(Lifetime::NextTurn)
                    .when("encased in ice")
            )
        );
    }
}
