use super::*;
use crate::catalog::{borrowing, core_plans as core, layers};
use core::ops::*;

pub(super) fn project(t: &mut Vec<Term>, input: RuleInput<'_>) -> Option<bool> {
    let RuleInput { card: c, slots, clause, key, binding, .. } = input;
    match binding {
        "continuous_properties"
        | "mark_loss_rule"
        | "named_power"
        | "position_power_rule"
        | "static_power_rule" => {
            let rule = layers::for_clause(slots, clause)?;
            if matches!(rule, layers::Rule::Unmodifiable)
                && key == "Static/0"
                && let Some((_, _, _, shape @ BodyShape::OuterRing)) =
                    core::bind(c, core::BODY_SHAPE)
            {
                body_shape(t, *shape);
            } else {
                continuous(t, rule, key)?;
            }
        }
        "borrowing" => borrowed(t, slots.borrowing?.1, key)?,
        "change_control" => change_control(t, core::bind(c, core::CHANGE_CONTROL)?.3),
        "court_rule" => court(t, core::bind(c, core::COURT_RULE)?.3),
        "interaction" => interaction(t, core::bind(c, core::INTERACTION)?.3),
        "animation_rule" => animation(t, core::bind(c, core::ANIMATION_RULE)?.3),
        "body_shape" => body_shape(t, core::bind(c, core::BODY_SHAPE)?.3),
        "digging_grant" => match core::bind(c, core::DIGGING_GRANT)?.3 {
            DiggingGrant::AllMinions { earth } => t.extend([
                read(Controller, R::Threshold, AtLeast)
                    .n(earth)
                    .when("Earth"),
                ongoing(Each, R::Keyword, Grant, Layer::Ability)
                    .at(Scope::Realm)
                    .when("minion gains Burrowing while threshold met"),
            ]),
            DiggingGrant::AlliedOnSites { diagonal } => t.push(
                ongoing(Ally, R::Keyword, Grant, Layer::Ability)
                    .at(Scope::Nearby)
                    .when(format!(
                        "allied minions atop sites gain Burrowing; diagonal: {diagonal}"
                    )),
            ),
        },
        "tether" => {
            let Tether::FollowAvatar {
                summon_here,
                prevent_separation,
            } = core::bind(c, core::TETHER)?.3;
            if summon_here {
                t.push(
                    read(Location, R::Location, Present)
                        .when("summon at controller's Avatar location"),
                );
            }
            if prevent_separation {
                t.push(
                    ongoing(Source, R::SelfMovement, Prevent, Layer::Restriction)
                        .when("moving away from controller's Avatar"),
                );
            }
            t.extend([
                Term::new(Controller, Op::Listen(E::Move)).when("controller's Avatar moves"),
                write(Source, R::Location, Set).when("follows controller's Avatar"),
                write(Source, R::Region, Set).when("follows controller's Avatar"),
                emit(Source, E::Move).when("successful follow relocation"),
            ]);
        }
        "protects_own_site" if slots.printed.named_at(c, key, clause)
            == Some(crate::dsl::printed::NamedPermission::ProtectOwnSite) => t.extend([
            ongoing(Location, R::Movement, Prevent, Layer::Restriction)
                .at(Scope::Here)
                .when("source's site cannot move"),
            ongoing(Location, R::Existence, Prevent, Layer::Restriction)
                .at(Scope::Here)
                .when("source's site cannot be destroyed"),
            ongoing(Location, R::Site, Prevent, Layer::Restriction)
                .at(Scope::Here)
                .when("source's site cannot be modified"),
        ]),
        "printed_keywords" => {
            let keywords = crate::catalog::keywords(c);
            if keywords & (1 << 23) != 0 {
                t.push(
                    write(Source, R::Movement, Prevent)
                        .layer(Layer::Restriction)
                        .until(Lifetime::Continuous)
                        .when("forced movement"),
                );
            }
            if crate::catalog::set(&c.keywords["charge"]) {
                t.push(
                    write(Source, R::Keyword, Grant)
                        .until(Lifetime::Permanent)
                        .when("Charge"),
                );
            }
            if c.has(crate::dsl::traits::Property::CantAttackSites) {
                t.push(
                    write(Source, R::Attack, Prevent)
                        .layer(Layer::Restriction)
                        .until(Lifetime::Continuous)
                        .when("site target"),
                );
            }
            if t.is_empty() {
                return None;
            }
        }
        _ => return None,
    }
    Some(true)
}

fn continuous(t: &mut Vec<Term>, rule: layers::Rule, key: &str) -> Option<()> {
    use layers::{
        Rule::*,
        ops::{MarkLoss, PositionPower, StaticPowerRule},
    };
    match rule {
        ProtectBearerFromMagic => t.extend([R::Targetable, R::Damage].map(|resource| {
            ongoing(Role::Bearer, resource, Prevent, Layer::Restriction).when("magic")
        })),
        RequireAdjacentCaster => t.extend([
            read(Ally, R::Keyword, Absent)
                .at(Scope::Adjacent)
                .when("Spellcaster"),
            ongoing(Source, R::Disabled, Set, Layer::Restriction)
                .when("no adjacent allied Spellcaster"),
        ]),
        ConvertAlliedTypes => t.extend(
            [
                ("Beast", "Monster"),
                ("Mortal", "Undead"),
                ("Angel", "Demon"),
            ]
            .map(|(from, to)| {
                ongoing(Ally, R::Type, Grant, Layer::Ability)
                    .at(Scope::Realm)
                    .when(format!("{from} also counts as {to}"))
            }),
        ),
        UnmodifiableExceptWards => {
            t.push(
                ongoing(Source, R::Abilities, Prevent, Layer::Restriction)
                    .when("cannot be modified except by Ward"),
            );
        }
        Unmodifiable => t.push(
            ongoing(Source, R::Abilities, Prevent, Layer::Restriction).when("cannot be modified"),
        ),
        ControlBearerSite => t.extend([
            read(Role::Bearer, R::Control, Observe).when("effective controller of eligible bearer"),
            read(Role::Bearer, R::Location, Observe).when("bearer can move between sites"),
            ongoing(Location, R::Control, Set, Layer::Control)
                .at(Scope::Here)
                .when("site occupied by bearer is controlled by bearer's controller"),
            write(Location, R::Control, Replace)
                .branch(Branch::Delayed)
                .when("restore saved site controller when the grant stops applying"),
        ]),
        ImmobileBelow(amount) => t.extend([
            read(Role::Bearer, R::Power, AtMost).n(i32::from(amount) - 1),
            ongoing(Role::Bearer, R::SelfMovement, Prevent, Layer::Restriction)
                .when(format!("immobile when power is below {amount}")),
        ]),
        DisableAboveWhenBurrowed => t.push(
            ongoing(Each, R::Disabled, Set, Layer::Restriction)
                .at(Scope::Here)
                .when("minions directly above source while it is burrowed"),
        ),
        RemoveEvil if key == "Static/0" => t.push(
            ongoing(Each, R::Type, Prevent, Layer::Restriction)
                .at(Scope::Realm)
                .when("minions no longer satisfy the Evil predicate"),
        ),
        RemoveEvil => t.extend([
            Term::new(Each, Op::Listen(E::Entry))
                .at(Scope::Realm)
                .when("entering minion"),
            write(Each, R::Tapped, Set)
                .at(Scope::Realm)
                .when("minions enter tapped while source active"),
        ]),
        SilenceArea => t.push(
            ongoing(Each, R::Abilities, Clear, Layer::Restriction)
                .when("minions occupying affected sites"),
        ),
        SilenceOthersByTimestamp => t.push(
            ongoing(Each, R::Abilities, Clear, Layer::Restriction)
                .at(Scope::Nearby)
                .when("other minions; applicable timestamp priority"),
        ),
        GroundOthers => t.push(
            ongoing(Each, R::Keyword, Clear, Layer::Restriction)
                .at(Scope::Realm)
                .when("other minions lose Airborne"),
        ),
        SilenceAndLockBearer => t.extend([
            ongoing(Role::Bearer, R::Abilities, Clear, Layer::Restriction).when("bearer silenced"),
            ongoing(Role::Bearer, R::Abilities, Prevent, Layer::Restriction)
                .when("bearer cannot be otherwise modified"),
            ongoing(Source, R::Equipment, Prevent, Layer::Restriction)
                .when("bearer cannot drop source"),
        ]),
        Loss(loss) => {
            let (role, resource, scope, condition) = match loss {
                MarkLoss::NearbyEnemyStealth => (Enemy, R::Stealth, Scope::Nearby, "nearby enemy"),
                MarkLoss::RealmEnemyStealth => (Enemy, R::Stealth, Scope::Realm, "enemy"),
                MarkLoss::EnemyStealthAtopNearbySites => {
                    (Enemy, R::Stealth, Scope::Nearby, "enemy atop nearby site")
                }
                MarkLoss::NearbyWard => (Each, R::Ward, Scope::Nearby, "site or unit"),
            };
            t.push(
                write(role, resource, Clear)
                    .at(scope)
                    .when(condition)
                    .when("source active"),
            );
        }
        NearbyCopies(name, counts_as) => {
            if counts_as {
                t.push(
                    ongoing(Source, R::Type, Grant, Layer::Ability)
                        .when(format!("counts as {name}")),
                );
            }
            t.push(
                ongoing(Source, R::Power, Add, Layer::Power)
                    .n(1)
                    .at(Scope::Nearby)
                    .branch(Branch::PerItem)
                    .when(format!("each other {name}")),
            );
        }
        BuriedCopies(name) => t.extend([
            read(Controller, R::Cemetery, Observe).when(name),
            ongoing(Source, R::Power, Add, Layer::Power)
                .n(1)
                .branch(Branch::PerItem)
                .when(format!("each {name} in controller's cemetery")),
        ]),
        Position(position) => {
            let (amount, condition) = match position {
                PositionPower::AtopTower(n) => (n, "atop a Tower"),
                PositionPower::BackRowWithoutRoyalty(n) => {
                    (n, "controller's back row without nearby royalty")
                }
                PositionPower::FurthestForward(n) => {
                    (n, "uniquely furthest forward among allied units")
                }
            };
            t.push(
                ongoing(Source, R::Power, Add, Layer::Power)
                    .n(amount)
                    .when(condition),
            );
            if matches!(position, PositionPower::AtopTower(_)) {
                t.extend(["Ranged", "Spellcaster"].map(|keyword| {
                    ongoing(Source, R::Keyword, Grant, Layer::Ability)
                        .when(keyword)
                        .when(condition)
                }));
            }
        }
        Static(rule) => {
            let (role, scope, condition) = match rule {
                StaticPowerRule::UncontestedNearbyAllies => {
                    (Ally, Scope::Nearby, "no enemies at source location")
                }
                StaticPowerRule::NearbyOrdinaryAlliesOfOrdinaryBearer => {
                    (Ally, Scope::Nearby, "Ordinary ally near an Ordinary bearer")
                }
                StaticPowerRule::EvilHere => (Each, Scope::Here, "Evil unit"),
            };
            t.push(
                ongoing(role, R::Power, Add, Layer::Power)
                    .n(1)
                    .at(scope)
                    .when(condition),
            );
        }
        _ => return None,
    }
    Some(())
}

fn borrowed(t: &mut Vec<Term>, rule: borrowing::ops::Borrow, key: &str) -> Option<()> {
    use borrowing::ops::{Borrow::*, Lifetime as BorrowLifetime};
    match (rule, key) {
        (SetAsideDragon { unique, .. }, "Setup/1") => t.extend([
            choice(Controller),
            read(Controller, R::Type, Present)
                .when(format!("Dragon outside registered piles, Unique required: {unique}")),
            write(Source, R::ReferenceCard, Set).when("public ability donor chosen at registration"),
        ]),
        (
            SetAsideDragon {
                mana,
                threshold,
                until,
                ..
            },
            "Activated/2",
        ) => {
            once_on_turn(t);
            t.extend([
                read(Source, R::ReferenceCard, Present).when("set-aside Dragon"),
                read(Controller, R::Mana, AtLeast).n(mana),
                write(Controller, R::Mana, Spend).n(mana),
                read(
                    Controller,
                    R::Threshold,
                    if threshold { AtLeast } else { Observe },
                )
                .when("set-aside Dragon's threshold"),
                write(Source, R::Abilities, Grant)
                    .until(if until == BorrowLifetime::ThisTurn {
                        Lifetime::Turn
                    } else {
                        Lifetime::Unknown
                    })
                    .when("abilities from set-aside Dragon"),
            ]);
        }
        (BanishAvatar { mana, .. }, "Activated/1") => t.extend([
            read(Controller, R::Mana, AtLeast).n(mana),
            choice(Controller),
            write(Controller, R::Mana, Spend).n(mana),
            transfer(Controller, R::Collection, R::Banished, 1).when("selected Avatar"),
            write(Source, R::Form, Set).when("replace current mask"),
        ]),
        (BanishAvatar { until, .. }, "Static/2") => t.extend([
            ongoing(Source, R::Abilities, Grant, Layer::Ability)
                .until(if until == BorrowLifetime::Mask {
                    Lifetime::UntilReplaced
                } else {
                    Lifetime::Turn
                })
                .when("masked Avatar abilities; lost on damage or new mask"),
            Term::new(Source, Op::Listen(E::Damage)).when("loss of mask on damage"),
            write(Source, R::Abilities, Clear)
                .when("remove mask's ability contributions after damage"),
        ]),
        (FightOtherUnits { adjacent_only }, "Activated/0") => {
            once_on_turn(t);
            let area = if adjacent_only { Scope::Adjacent } else { Scope::Nearby };
            target_ward(t, Selected, area, Branch::Always);
            target_ward(t, Secondary, area, Branch::Always);
            t.extend([
                choice(Controller),
                read(Selected, R::Location, Present).at(area)
                    .when("first target is not the source"),
                read(Secondary, R::Location, Present)
                    .when("second target is neither the source nor the first target and shares the first target's location"),
                emit(Selected, E::Strike).when("neither target blocked the fight, first unit fights second"),
                emit(Secondary, E::Strike).when("neither target blocked the fight, second unit fights first"),
            ]);
        }
        (BanishDeadMinion { .. }, "Genesis/0") => t.extend([
            choice(Controller),
            transfer(Owner, R::Cemetery, R::Banished, 1).when("chosen dead minion"),
            write(Source, R::Counter, Set).when("record donor card for equipment grant"),
        ]),
        (BanishDeadMinion { grant_types }, "Static/1") => {
            t.push(
                ongoing(Role::Bearer, R::Abilities, Grant, Layer::Ability)
                    .when("minion bearer gains banished minion's printed abilities"),
            );
            if grant_types {
                t.push(
                    ongoing(Role::Bearer, R::Type, Grant, Layer::Ability)
                        .when("minion bearer gains banished minion's printed types"),
                );
            }
        }
        (
            PrintedInRealm {
                avatars,
                spellcasters,
            },
            "Static/0",
        ) => t.extend([
            read(Each, R::Abilities, Observe)
                .at(Scope::Realm)
                .when(format!(
                    "other active printed donors; Avatars: {avatars}, Spellcasters: {spellcasters}"
                )),
            ongoing(Source, R::Abilities, Grant, Layer::Ability)
                .at(Scope::Realm)
                .when("other printed abilities of eligible permanents in realm"),
        ]),
        (RepeatDeathrite { surface_only }, "Static/0") => t.extend([
            ongoing(Each, R::Abilities, Grant, Layer::Ability)
                .at(Scope::Here)
                .when(format!(
                    "Deathrite abilities may resolve as Genesis; surface only: {surface_only}"
                )),
            Term::new(Each, Op::Listen(E::Genesis))
                .at(Scope::Here)
                .when("run eligible Deathrite program on Genesis"),
        ]),
        (DestroyStruckSite { .. }, "Activated/0") => units::site_action(t, true),
        (DestroyStruckSite { digest, .. }, "Activated/1") => {
            artifact_tap(t, Source, false);
            t.extend([
                read(Source, R::Counter, AtLeast)
                    .n(digest)
                    .when("has digestible site"),
                write(Source, R::Counter, Add)
                    .n(-i32::from(digest))
                    .branch(Branch::Alternative)
                    .when("consume digested site"),
                write(Source, R::SelfMovement, Grant)
                    .branch(Branch::Alternative)
                    .when("clear immobility after digestion"),
            ]);
        }
        (DestroyStruckSite { .. }, "Trigger/2") => t.extend([
            Term::new(Source, Op::Listen(E::Attack)).when("successful attack on site"),
            write(Location, R::Site, Replace)
                .at(Scope::AtDestination)
                .when("destroy successful attack's site"),
            emit(Location, E::Destroy).at(Scope::AtDestination),
            write(Source, R::Counter, Add)
                .n(1)
                .when("site available to digest"),
        ]),
        (
            DestroyStruckSite {
                immobilize: true, ..
            },
            "Static/3",
        ) => {
            t.push(
                ongoing(Source, R::SelfMovement, Prevent, Layer::Restriction)
                    .when("after destroying site until digestion"),
            );
        }
        (StepAfterFirstAttack { .. }, "Trigger/1") => {
            t.extend([
                Term::new(Source, Op::Listen(E::Attack)).when("first attack of this turn"),
                choice(Controller).branch(Branch::Optional),
                write(Source, R::Location, Set)
                    .branch(Branch::Optional)
                    .at(Scope::Adjacent)
                    .when("legal optional step"),
                emit(Source, E::Move).branch(Branch::Optional),
            ]);
        }
        (StepAfterFirstAttack { may_attack: true }, "Trigger/2") => t.extend([
            choice(Controller).branch(Branch::Optional),
            emit(Source, E::Attack)
                .branch(Branch::Optional)
                .at(Scope::Here)
                .when("attack unit after follow-up step"),
        ]),
        _ => return None,
    }
    Some(())
}

fn change_control(t: &mut Vec<Term>, rule: ChangeControl) {
    use ChangeControl::*;
    match rule {
        BanishDeadCopyUntilNextStart { both_cemeteries } => {
            once_on_turn(t);
            t.extend([
                choice(Controller).branch(Branch::Optional),
                transfer(Owner, R::Cemetery, R::Banished, 1)
                    .when(format!("dead minion; both cemeteries allowed: {both_cemeteries}")),
                write(Source, R::Form, Set).until(Lifetime::NextTurn).when("copy selected minion"),
                write(Source, R::Form, Set).branch(Branch::Delayed).when("pre-copy form at next own start"),
            ]);
        }
        AvatarDiscardToControl { diagonal } => t.extend([
            ongoing(Each, R::Abilities, Grant, Layer::Ability).at(Scope::Nearby)
                .when(format!("Avatar gains payment and control activation; diagonal: {diagonal}")),
            transfer(Any, R::Hand, R::Cemetery, 1).when("activating Avatar's player discards"),
            write(Source, R::Control, Set).layer(Layer::Control).when("activating Avatar's player"),
        ]),
        MayGiveToHostForNextTurnTruce { other_controller } => t.extend([
            Term::new(Source, Op::Listen(E::Entry))
                .when(format!("enters site; different site controller required: {other_controller}")),
            choice(Controller).branch(Branch::Optional),
            write(Source, R::Control, Set).layer(Layer::Control).branch(Branch::Optional).when("give to host site controller"),
            write(Host, R::Attack, Prevent).layer(Layer::Restriction).until(Lifetime::NextTurn)
                .when("host-controlled units cannot attack player who gave the offering on host's next turn"),
        ]),
        ControlHereWhilePresent { tapped_only } => t.extend([
            read(Each, R::Tapped, if tapped_only { Present } else { Observe }).at(Scope::Here).when("minion"),
            write(Each, R::Control, Set).at(Scope::Here).layer(Layer::Control).until(Lifetime::SourcePresent)
                .when("eligible minions under source controller"),
            write(Each, R::Control, Set).layer(Layer::Control).branch(Branch::Delayed)
                .when("restore prior controllers when source leaves realm"),
        ]),
        NextAvatarStrikePullBothHere { allied_only } => t.extend([
            write(Source, R::Activation, Set).until(Lifetime::Turn).when("arm next qualifying strike"),
            Term::new(Any, Op::Listen(E::Strike)).until(Lifetime::Turn)
                .when(format!("strike against Avatar; allied striker required: {allied_only}")),
            write(Selected, R::Location, Set).at(Scope::Here).when("relocate striker if able"),
            write(Secondary, R::Location, Set).at(Scope::Here).when("relocate struck Avatar if able"),
            emit(Selected, E::Move).at(Scope::Here).when("successful relocation"),
            emit(Secondary, E::Move).at(Scope::Here).when("successful relocation"),
            write(Source, R::Activation, Clear).when("consume qualifying strike trigger"),
        ]),
    }
}

fn court(t: &mut Vec<Term>, rule: CourtRule) {
    use CourtRule::*;
    match rule {
        DisableCourtsUntilNextStart { exclude_source } => t.push(
            write(Each, R::Disabled, Set)
                .layer(Layer::Restriction)
                .until(Lifetime::NextTurn)
                .at(Scope::Realm)
                .when(format!("Courts; exclude source: {exclude_source}")),
        ),
        DisableHostSite { surface_only } => t.push(
            ongoing(Location, R::Abilities, Clear, Layer::Restriction)
                .at(Scope::Here)
                .when(format!(
                    "host site's abilities disabled; surface source: {surface_only}"
                )),
        ),
        SurchargeByRarity { elite, unique } => t.extend(
            [(elite, "Elite"), (unique, "Unique")].map(|(amount, rarity)| {
                ongoing(Any, R::CastCost, Add, Layer::Ability)
                    .n(amount)
                    .when(format!("{rarity} spell"))
            }),
        ),
        CasterSurcharge { nearby } => t.push(
            ongoing(Any, R::CastCost, Add, Layer::Ability)
                .at(Scope::Nearby)
                .n(nearby)
                .when("spell cast by nearby Spellcaster"),
        ),
        FirstNewElementDiscount { amount } => t.extend([
            ongoing(Role::Bearer, R::CastCost, Add, Layer::Ability)
                .n(-i32::from(amount))
                .when("first spell of a given element cast by bearer this turn"),
            write(Role::Bearer, R::Activation, Set)
                .until(Lifetime::Turn)
                .when("record used element discounts"),
        ]),
    }
}

fn interaction(t: &mut Vec<Term>, rule: Interaction) {
    use Interaction::*;
    match rule {
        ReplaceAttackWithRescue { mortals_only } => t.extend([
            Term::new(Source, Op::Listen(E::Attack)).when("would successfully attack enemy site"),
            choice(Controller).branch(Branch::Optional),
            read(Controller, R::Cemetery, Present).when(format!(
                "eligible dead minion; Mortal required: {mortals_only}"
            )),
            write(Source, R::Attack, Prevent)
                .layer(Layer::Replacement)
                .when("replace successful site attack"),
            transfer(Controller, R::Cemetery, R::Realm, 1)
                .at(Scope::Here)
                .branch(Branch::Optional),
        ].into_iter().chain(successful_ally_entry_here())),
        ConstrictUntilUntapKill { may_step } => {
            artifact_tap(t, Source, true);
            if may_step {
                t.extend([
                    choice(Controller).branch(Branch::Optional),
                    write(Source, R::Location, Set)
                        .at(Scope::Adjacent)
                        .branch(Branch::Optional)
                        .when("legal step"),
                    emit(Source, E::Move).branch(Branch::Optional),
                ]);
            }
            t.extend([
                choice(Controller),
                read(Selected, R::Type, Present)
                    .at(Scope::Here)
                    .when("eligible minion"),
                write(Selected, R::Equipment, Set).when("carried by source"),
                write(Selected, R::Disabled, Set)
                    .until(Lifetime::SourcePresent)
                    .when("while constricted"),
                Term::new(Source, Op::Listen(E::Untap)).until(Lifetime::NextUntap),
                write(Source, R::Tapped, Prevent)
                    .layer(Layer::Replacement)
                    .until(Lifetime::NextUntap)
                    .when("prevents untap if target still constricted"),
                write(Selected, R::Existence, Remove)
                    .branch(Branch::Delayed)
                    .when("still constricted when source would untap"),
                emit(Selected, E::Death)
                    .branch(Branch::Delayed)
                    .when("still constricted when source would untap"),
            ]);
        }
        RestingDisable { here, forward } => {
            if here {
                t.push(
                    ongoing(Each, R::Disabled, Set, Layer::Restriction)
                        .at(Scope::Here)
                        .when("other minion at rest"),
                );
            }
            if forward {
                t.push(
                    ongoing(Each, R::Disabled, Set, Layer::Restriction)
                        .at(Scope::Forward)
                        .when("other minion at rest one step forward"),
                );
            }
        }
        RangedDuringBasicMove { include_origin } => t.extend([
            Term::new(Source, Op::Listen(E::Move)).when("basic movement"),
            choice(Controller)
                .branch(Branch::Optional)
                .at(Scope::AlongPath),
            emit(Source, E::Strike)
                .branch(Branch::Optional)
                .at(Scope::AlongPath)
                .when(format!(
                    "ranged strike along basic movement path; origin allowed: {include_origin}"
                )),
        ]),
        TargetPriority {
            source,
            site,
            occupant,
        } => {
            for (priority, subject) in [
                (source, "source"),
                (site, "source site or location"),
                (occupant, "other occupant"),
            ] {
                t.push(ongoing(Any, R::Targetable, Replace, Layer::Restriction).n(priority)
                    .when(format!("{subject}; select highest eligible priority for spell or non-basic ability")));
            }
        }
        TapNextFreeCastHere { dragon_only } => {
            artifact_tap(t, Source, true);
            t.push(
                write(Controller, R::CastCost, Set)
                    .n(0)
                    .at(Scope::Here)
                    .until(Lifetime::Turn)
                    .when(format!(
                        "next qualifying cast here; Dragon only: {dragon_only}"
                    )),
            );
        }
    }
}

fn animation(t: &mut Vec<Term>, rule: AnimationRule) {
    use AnimationRule::*;
    match rule {
        AnimateAdjacentArtifacts { power } => t.extend([
            ongoing(Each, R::Form, Set, Layer::Ability)
                .at(Scope::Adjacent)
                .when("eligible artifact animated to Automaton"),
            ongoing(Each, R::Power, Set, Layer::Power)
                .at(Scope::Adjacent)
                .n(power)
                .when("animated artifact"),
            ongoing(Each, R::Abilities, Grant, Layer::Ability)
                .at(Scope::Adjacent)
                .when("animated artifacts' bearer abilities"),
        ]),
        TapToControlAndAnimateAtCost { diagonal } => {
            artifact_tap(t, Source, true);
            t.extend([
                choice(Controller),
                read(Selected, R::Location, Present)
                    .at(Scope::Nearby)
                    .when(format!("eligible artifact; diagonal: {diagonal}")),
                read(Selected, R::CastCost, Observe),
                write(Selected, R::Control, Set)
                    .until(Lifetime::SourcePresent)
                    .when("gain control while source remains"),
                write(Selected, R::Form, Set)
                    .until(Lifetime::SourcePresent)
                    .when("Automaton with own bearer abilities"),
                write(Selected, R::Power, Set)
                    .until(Lifetime::SourcePresent)
                    .when("power equals printed cost"),
                write(Selected, R::Form, Set)
                    .branch(Branch::Delayed)
                    .when("revert when source leaves"),
                write(Selected, R::Control, Set)
                    .branch(Branch::Delayed)
                    .when("restore prior controller"),
            ]);
        }
        OnCastMayAnimateAuraUntilNextStart { same_region } => t.extend([
            Term::new(Controller, Op::Listen(E::Cast)),
            choice(Controller).branch(Branch::Optional),
            read(Selected, R::Type, Present)
                .when(format!("Aura; same region required: {same_region}")),
            read(Selected, R::CastCost, Observe),
            write(Selected, R::Form, Set)
                .until(Lifetime::NextTurn)
                .when("aura minion until controller's next turn"),
            write(Selected, R::Power, Set)
                .until(Lifetime::NextTurn)
                .when("power equals printed cost"),
            write(Selected, R::Form, Set)
                .branch(Branch::Delayed)
                .when("revert to aura"),
        ]),
    }
}

fn body_shape(t: &mut Vec<Term>, rule: BodyShape) {
    match rule {
        BodyShape::Expand {
            void_only,
            power_per_location,
        } => t.extend([
            ongoing(Source, R::SelfMovement, Replace, Layer::Ability)
                .when("extend from any occupied part"),
            write(Source, R::Location, Add)
                .until(Lifetime::Permanent)
                .when("keeps every occupied location"),
            ongoing(Source, R::Power, Add, Layer::Power)
                .n(power_per_location)
                .branch(Branch::PerItem)
                .when(format!(
                    "per occupied location; count void only: {void_only}"
                )),
        ]),
        BodyShape::SquareTwoByTwo => t.push(
            ongoing(Source, R::Location, Set, Layer::Ability)
                .n(4)
                .when("2×2 occupied footprint"),
        ),
        BodyShape::OuterRing => t.push(
            ongoing(Source, R::Location, Set, Layer::Ability)
                .at(Scope::OuterRows)
                .when("occupies all outer locations safely"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_grants_preserve_printed_types_and_evil_prevention_does_not_clear_keywords() {
        let mut terms = Vec::new();
        assert_eq!(
            continuous(&mut terms, layers::Rule::ConvertAlliedTypes, "Static/0"),
            Some(())
        );
        assert_eq!(terms.len(), 3);
        assert!(
            terms
                .iter()
                .all(|term| term.role == Ally && term.op == Op::Write(R::Type, Grant))
        );

        terms.clear();
        assert_eq!(
            continuous(&mut terms, layers::Rule::RemoveEvil, "Static/0"),
            Some(())
        );
        assert_eq!(terms[0].op, Op::Write(R::Type, Prevent));
        assert!(
            !terms
                .iter()
                .any(|term| term.op == Op::Write(R::Keyword, Clear))
        );
    }

    #[test]
    fn deed_reads_bearer_control_and_restores_the_previous_site_controller() {
        let mut terms = Vec::new();
        assert_eq!(
            continuous(&mut terms, layers::Rule::ControlBearerSite, "Static/0"),
            Some(())
        );
        assert!(
            terms
                .iter()
                .any(|term| term.role == Bearer && term.op == Op::Read(R::Control, Observe))
        );
        assert!(terms.iter().any(|term| term.role == Location
            && term.op == Op::Write(R::Control, Replace)
            && term.branch == Branch::Delayed));
    }
}
