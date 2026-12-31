use super::core::ops::*;
use super::*;

pub(super) fn project(
    t: &mut Vec<Term>,
    c: &Card,
    clause: &str,
    key: &str,
    binding: &str,
) -> Option<bool> {
    let radius = |diagonal| {
        if diagonal {
            Scope::Nearby
        } else {
            Scope::Adjacent
        }
    };
    match binding {
        "site_arrival" => match *core::occurrence(c, key, clause, core::SITE_ARRIVAL)? {
            SiteArrival::EnemyLifePerNearbySite { loss } => t.extend([
                read(Enemy, R::Control, Observe)
                    .at(Scope::Nearby)
                    .when("sites controlled by enemy avatar"),
                write(Enemy, R::Life, Add)
                    .n(-i32::from(loss))
                    .branch(Branch::PerItem),
            ]),
            SiteArrival::ChoosePermanentAffinity { elements } => {
                t.push(choice(Controller));
                for (bit, element) in crate::catalog::ELEMENTS.into_iter().enumerate() {
                    if elements & (1 << bit) != 0 {
                        t.push(
                            write(Source, R::Threshold, Grant)
                                .n(1)
                                .until(Lifetime::Permanent)
                                .when(element)
                                .when("if this affinity was selected"),
                        );
                    }
                }
            }
        },
        "site_sacrifice" => match *core::occurrence(c, key, clause, core::SITE_SACRIFICE)? {
            SiteSacrifice::DestroySite { diagonal } => t.extend([
                choice(Controller),
                write(Source, R::Existence, Remove).when("sacrifice this site"),
                emit(Source, E::Sacrifice),
                write(Selected, R::Existence, Remove)
                    .at(radius(diagonal))
                    .when("target site"),
                emit(Selected, E::Destroy).branch(Branch::Success),
            ]),
        },
        "site_engagement" => match *core::occurrence(c, key, clause, core::SITE_ENGAGEMENT)? {
            SiteEngagement::FightHere {
                attack,
                defend,
                once,
            } => {
                if once {
                    t.extend([
                        read(Source, R::Activation, Absent).when("unused this turn"),
                        write(Source, R::Activation, Set)
                            .until(Lifetime::Turn)
                            .branch(Branch::Success),
                    ]);
                }
                for (enabled, event) in [(attack, "attack"), (defend, "defend")] {
                    if enabled {
                        t.push(
                            continuous(write(Source, R::Attack, Grant), Layer::Restriction)
                                .at(Scope::Here)
                                .when(event)
                                .when("against enemy unit"),
                        );
                    }
                }
                t.extend([
                    choice(Controller).branch(Branch::Optional),
                    emit(Source, E::Strike).branch(Branch::Success),
                    write(Enemy, R::Damage, Add)
                        .when("strike damage from this site")
                        .at(Scope::Here),
                ]);
            }
            SiteEngagement::DiscardSpellOnSuccess { first_only } => {
                t.push(listen(Source, E::Attack).when("successful attack against this site"));
                if first_only {
                    t.extend([
                        read(Source, R::Activation, Absent).when("first successful attack"),
                        write(Source, R::Activation, Set).until(Lifetime::Permanent),
                    ]);
                }
                t.extend([
                    choice(Controller).when("spell in controller's hand"),
                    transfer(Controller, R::Hand, R::Cemetery, 1).when("discarded spell"),
                    emit(Controller, E::Discard).branch(Branch::Success),
                ]);
            }
        },
        "site_caster_grant" => match *core::occurrence(c, key, clause, core::SITE_CASTER_GRANT)? {
            SiteCasterGrant::ThisTurn {
                air,
                next_magic_discount,
            } => t.extend([
                read(Controller, R::Threshold, AtLeast).n(air).when("air"),
                write(Source, R::Keyword, Grant)
                    .until(Lifetime::Turn)
                    .when("Spellcaster"),
                write(Controller, R::CastCost, Add)
                    .n(-i32::from(next_magic_discount))
                    .until(Lifetime::Turn)
                    .when("next magic cast by this site"),
            ]),
        },
        "site_stack" => match *core::occurrence(c, key, clause, core::SITE_STACK)? {
            SiteStack::Foundation { group } => t.extend([
                choice(Controller).branch(Branch::Optional),
                continuous(write(Location, R::Site, Grant), Layer::Restriction)
                    .at(Scope::Here)
                    .when(format!("matching crown in stack group {group}")),
                write(Location, R::Site, Replace)
                    .at(Scope::Here)
                    .when(format!("completed stack group {group}"))
                    .branch(Branch::Success),
            ]),
            SiteStack::Crown {
                group,
                draw: count,
                may_cast_free,
            } => {
                t.push(
                    read(Source, R::Site, Present).when(format!("completed stack group {group}")),
                );
                t.extend(draw(Controller, count.into()));
                if may_cast_free {
                    t.extend([
                        choice(Controller)
                            .when("eligible spell to cast")
                            .branch(Branch::Optional),
                        write(Controller, R::CastCost, Set)
                            .n(0)
                            .branch(Branch::Optional)
                            .when("selected spell"),
                        emit(Controller, E::Cast).branch(Branch::Success),
                    ]);
                }
            }
            SiteStack::BanishForCollectionSite { rarity } => t.extend([
                read(Controller, R::Collection, Present).when(format!("{rarity:?} site")),
                choice(Controller).branch(Branch::Optional),
                transfer(Owner, R::Realm, R::Banished, 1)
                    .when("this site")
                    .branch(Branch::Success),
                transfer(Controller, R::Collection, R::Realm, 1)
                    .at(Scope::Here)
                    .when(format!("{rarity:?} site"))
                    .branch(Branch::Success),
                emit(Controller, E::SitePlay).branch(Branch::Success),
            ]),
        },
        "site_upkeep" => match *core::occurrence(c, key, clause, core::SITE_UPKEEP)? {
            SiteUpkeep::LoseLifeGainMana { loss, mana } => t.extend([
                read(Host, R::Control, Observe).when("whose turn begins"),
                write(Any, R::Life, Add)
                    .n(-i32::from(loss))
                    .when("host site's controller"),
                write(Any, R::Mana, Add)
                    .n(mana)
                    .until(Lifetime::Turn)
                    .when("host site's controller"),
            ]),
        },
        "site_flight" => match *core::occurrence(c, key, clause, core::SITE_FLIGHT)? {
            SiteFlight::ToVacancy {
                air,
                diagonal,
                once_per_turn,
            } => {
                let scope = radius(diagonal);
                t.push(read(Controller, R::Threshold, AtLeast).n(air).when("air"));
                if once_per_turn {
                    t.extend([
                        read(Source, R::Activation, Absent).when("unused on controller's turn"),
                        write(Source, R::Activation, Set)
                            .until(Lifetime::Turn)
                            .branch(Branch::Success),
                    ]);
                }
                t.extend([
                    choice(Controller).when("vacant void"),
                    write(Source, R::Location, Set).at(scope),
                    write(Each, R::Location, Set)
                        .at(scope)
                        .when("occupants carried with moving site"),
                    emit(Source, E::Move).branch(Branch::Success),
                ]);
            }
        },
        "site_overlap" => match *core::occurrence(c, key, clause, core::SITE_OVERLAP)? {
            SiteOverlap::AdditionalVoid => t.push(
                continuous(write(Location, R::Region, Grant), Layer::Ability)
                    .at(Scope::Here)
                    .when("also void"),
            ),
        },
        "site_exchange" => match *core::occurrence(c, key, clause, core::SITE_EXCHANGE)? {
            SiteExchange::OnEntry { diagonal } => t.extend([
                choice(Controller).when("valid second site"),
                read(Selected, R::Site, Present).at(radius(diagonal)),
                write(Source, R::Location, Replace).when("other site's square"),
                write(Selected, R::Location, Replace).when("source site's square"),
                write(Each, R::Location, Replace).when("normal-size occupants move with each site"),
                emit(Source, E::Move).branch(Branch::Success),
                emit(Selected, E::Move).branch(Branch::Success),
            ]),
        },
        "site_contact" => match *core::occurrence(c, key, clause, core::SITE_CONTACT)? {
            SiteContact::KillEnteringMinion { spare_airborne } => t.extend([
                listen(Selected, E::Entry)
                    .at(Scope::Here)
                    .when("minion at either level"),
                write(Selected, R::Existence, Remove)
                    .at(Scope::Here)
                    .when(if spare_airborne {
                        "non-Airborne"
                    } else {
                        "any Airborne status"
                    }),
                emit(Selected, E::Death).branch(Branch::Success),
            ]),
            SiteContact::CrossingDamage {
                enemies_only,
                amount,
            } => {
                let role = if enemies_only { Enemy } else { Each };
                t.extend([
                    listen(role, E::Entry).at(Scope::Here),
                    listen(role, E::Move).at(Scope::Here).when("departure"),
                ]);
                t.extend(damage(role, amount.into()).map(|term| term.at(Scope::Here)));
            }
        },
        "site_event" => match *core::occurrence(c, key, clause, core::SITE_EVENT)? {
            SiteEvent::ReactivateAdjacentTrap { discount } => t.extend([
                choice(Controller)
                    .when("eligible adjacent Trap")
                    .branch(Branch::Optional),
                write(Controller, R::CastCost, Add)
                    .n(-i32::from(discount))
                    .when("Trap replay cost")
                    .branch(Branch::Optional),
                emit(Selected, E::Activated)
                    .at(Scope::Adjacent)
                    .branch(Branch::Success),
            ]),
            SiteEvent::FirstAvatarStopDrawAndSkip { draw: count } => {
                t.extend([
                    listen(Selected, E::Move)
                        .at(Scope::Here)
                        .when("first Avatar to stop here"),
                    write(Source, R::Activation, Set).until(Lifetime::Permanent),
                ]);
                t.extend(zones::declared_for(Selected, count));
                t.push(write(Selected, R::Initiative, Prevent).n(1).when("skip next turn"));
            }
            SiteEvent::PullWaterBodyOneStep { minions_only } => {
                t.extend([
                    listen(Controller, E::Start),
                    choice(Controller).branch(Branch::Optional),
                ]);
                t.extend(forced_step(Each).map(|term| {
                    term.at(Scope::Adjacent)
                        .branch(Branch::Optional)
                        .when(if minions_only {
                            "minion in this body of water moving toward source"
                        } else {
                            "unit in this body of water moving toward source"
                        })
                }));
            }
            SiteEvent::NearbyAngelOrWardAffinity {
                air,
                earth,
                fire,
                water,
            } => {
                t.extend([
                    read(Ally, R::Type, Present).at(Scope::Nearby).when("Angel"),
                    read(Ally, R::Ward, Present).at(Scope::Nearby),
                ]);
                for (element, count) in crate::catalog::ELEMENTS
                    .into_iter()
                    .zip([air, earth, fire, water])
                {
                    if count > 0 {
                        t.push(
                            continuous(
                                write(Controller, R::Threshold, Add).n(count),
                                Layer::Ability,
                            )
                            .when(element)
                            .when("controller controls a nearby Angel or Ward"),
                        );
                    }
                }
            }
        },
        "area_silence" => match *core::occurrence(c, key, clause, core::AREA_SILENCE)? {
            AreaSilence::Affected { sites, artifacts } => {
                for (enabled, role, target) in
                    [(sites, Location, "sites"), (artifacts, Each, "artifacts")]
                {
                    if enabled {
                        t.push(
                            continuous(write(role, R::Abilities, Remove), Layer::Ability)
                                .at(Scope::Here)
                                .when(target),
                        );
                    }
                }
            }
        },
        "terrain_policy" => match *core::occurrence(c, key, clause, core::TERRAIN_POLICY)? {
            TerrainPolicy::EnterUnderOpponent => {
                t.push(write(Source, R::Control, Set).when("opponent gains control as site enters"))
            }
            TerrainPolicy::BlockSummons { here, front } => {
                for (enabled, scope) in [(here, Scope::Here), (front, Scope::Forward)] {
                    if enabled {
                        t.push(
                            continuous(write(Location, R::Site, Prevent), Layer::Restriction)
                                .at(scope)
                                .when("minion summons by either player"),
                        );
                    }
                }
            }
            TerrainPolicy::BlockGroundBorder { top } => t.push(
                continuous(write(Each, R::Movement, Prevent), Layer::Restriction)
                    .at(Scope::AlongPath)
                    .when(if top {
                        "ground movement across top border"
                    } else {
                        "ground movement across designated border"
                    }),
            ),
            TerrainPolicy::ForbidEntry { min_power } => t.extend([
                read(Each, R::Power, AtLeast)
                    .n(min_power)
                    .at(Scope::AtDestination),
                continuous(write(Each, R::Movement, Prevent), Layer::Restriction)
                    .at(Scope::AtDestination)
                    .when("units meeting power threshold entering this site"),
            ]),
        },
        "edge_rule" => match *core::occurrence(c, key, clause, core::EDGE_RULE)? {
            EdgeRule::ConnectOpposite => t.push(
                continuous(write(Location, R::Movement, Grant), Layer::Restriction)
                    .at(Scope::Realm)
                    .when("opposite edges become adjacent"),
            ),
            EdgeRule::Forbid { crossing, shifting } => {
                t.push(
                    continuous(write(Location, R::Movement, Prevent), Layer::Restriction)
                        .at(Scope::Realm)
                        .when("connecting edges"),
                );
                if crossing {
                    t.push(
                        continuous(write(Each, R::Movement, Prevent), Layer::Restriction)
                            .at(Scope::AlongPath)
                            .when("crossing realm edges"),
                    );
                }
                if shifting {
                    t.push(
                        continuous(write(Location, R::Location, Prevent), Layer::Restriction)
                            .at(Scope::Realm)
                            .when("shifting realm edges"),
                    );
                }
            }
        },
        "atlas_replacement" => match *core::occurrence(c, key, clause, core::ATLAS_REPLACEMENT)? {
            AtlasReplacement::ColumnFromControllers { start_at_home } => t.extend([
                read(Location, R::Site, Observe)
                    .at(Scope::Realm)
                    .when("sites in affected column")
                    .when(if start_at_home {
                        "from caster's back row forward"
                    } else {
                        "in runtime traversal order"
                    }),
                read(Each, R::Control, Observe).when("controlled sites in that column"),
                write(Location, R::Site, Replace)
                    .branch(Branch::PerItem)
                    .when("return or remove prior site per replacement rules"),
                transfer(Any, R::Atlas, R::Realm, 1)
                    .branch(Branch::PerItem)
                    .when("top site of each replaced site's controller"),
                emit(Any, E::SitePlay)
                    .branch(Branch::Success)
                    .branch(Branch::PerItem),
            ]),
        },
        "end_site_removal" => match *core::occurrence(c, key, clause, core::END_SITE_REMOVAL)? {
            EndSiteRemoval::MayBanishAdjacent { except_avatar } => t.extend([
                choice(Controller).branch(Branch::Optional),
                read(Selected, R::Site, Present)
                    .at(Scope::Adjacent)
                    .when(if except_avatar {
                        "unless there's an Avatar there"
                    } else {
                        "eligible adjacent site"
                    }),
                transfer(Owner, R::Realm, R::Banished, 1)
                    .at(Scope::Adjacent)
                    .branch(Branch::Success)
                    .when("selected site"),
            ]),
        },
        "atlas_spell" => match *core::occurrence(c, key, clause, core::ATLAS_SPELL)? {
            AtlasSpell::DrawThenMayPlay { draw: count, water } => {
                let (_, full, _, _) = core::bind(c, core::ATLAS_SPELL)?;
                if key == "Cast/0" {
                    t.extend([
                        transfer(Controller, R::Atlas, R::Hand, count.into()),
                        emit(Controller, E::Draw),
                    ]);
                }
                if key == "Cast/1" || *full == clause {
                    t.extend([
                        choice(Controller).branch(Branch::Optional).when(if water {
                            "water site and destination"
                        } else {
                            "land site and destination"
                        }),
                        transfer(Controller, R::Hand, R::Realm, 1)
                            .branch(Branch::Success)
                            .when(if water { "water site" } else { "land site" }),
                        emit(Controller, E::SitePlay).branch(Branch::Success),
                    ]);
                }
            }
        },
        "atlas_play" => match *core::occurrence(c, key, clause, core::ATLAS_PLAY)? {
            AtlasPlay::TopAdjacentOnly { move_there } => {
                tap(t);
                t.push(choice(Controller).at(Scope::Adjacent));
                play_adjacent_atlas_top(t);
                if move_there {
                    t.push(
                        write(Source, R::Location, Set)
                            .at(Scope::Adjacent)
                            .branch(Branch::Success)
                            .when("move to newly played site"),
                    );
                }
            }
            AtlasPlay::ReplaceRubble {
                fill_void_after_earth,
            } => {
                if key.starts_with("Genesis/") {
                    t.extend([
                        listen(Controller, E::SitePlay).when("Earth site was played"),
                        choice(Controller)
                            .at(Scope::Adjacent)
                            .when("void adjacent to avatar"),
                        write(Location, R::Site, Create)
                            .n(fill_void_after_earth)
                            .at(Scope::Adjacent)
                            .when("Rubble in selected void"),
                    ]);
                } else {
                    tap(t);
                    t.extend([
                        choice(Controller)
                            .at(Scope::Adjacent)
                            .when("adjacent Rubble"),
                        write(Location, R::Site, Replace)
                            .at(Scope::Adjacent)
                            .when("replace selected Rubble"),
                    ]);
                    play_adjacent_atlas_top(t);
                }
            }
        },
        _ => return None,
    }
    Some(true)
}

fn play_adjacent_atlas_top(t: &mut Vec<Term>) {
    t.extend([
        transfer(Controller, R::Atlas, R::Realm, 1).at(Scope::Adjacent).when("top site"),
        emit(Controller, E::SitePlay).branch(Branch::Success),
    ]);
}
