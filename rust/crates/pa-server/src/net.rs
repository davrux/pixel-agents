//! The Bevy and lightyear side of the world: connections become sessions, commands reach their
//! zone, the zones tick, the engine's state is mirrored into replicated components, and the
//! outbox goes out.
//!
//! **Rooms.** Every live zone has one lightyear room. Its pawns and its zone entity carry
//! `Rooms::single(room)`, and so does the link of every session standing in it, so a client
//! receives exactly its zone's entities. Travel re-inserts the link's `Rooms`: the old zone's
//! entities despawn on that client, the new zone's spawn, and the join sequence follows.
//!
//! **Change detection drives replication.** A component is written only when its value
//! differs, so a still world replicates nothing.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bevy::prelude::*;
use lightyear::netcode::prelude::server::TokenUserData;
use lightyear::prelude::server::*;
use lightyear::prelude::*;
use pa_api::bus::ControlEvent;
use pa_api::ingest::FeedEvent;
use pa_proto::*;
use tokio::sync::{broadcast, mpsc};

use crate::room::{Out, Sid};
use crate::world::World;

/// The world, as a Bevy resource. The engine holds boxed closures that are `Send` but not
/// `Sync`, so it sits in a `Mutex` — reached through `&mut` (`get_mut`), never locked.
#[derive(Resource)]
pub struct WorldRes(pub std::sync::Mutex<World>);

impl WorldRes {
    pub fn new(w: World) -> WorldRes {
        WorldRes(std::sync::Mutex::new(w))
    }
    pub fn w(&mut self) -> &mut World {
        self.0.get_mut().unwrap_or_else(|p| p.into_inner())
    }
}

/// What the HTTP side tells the world.
#[derive(Resource)]
pub struct Inbound {
    pub bus: broadcast::Receiver<ControlEvent>,
    pub feed: Option<mpsc::Receiver<FeedEvent>>,
}

/// Link entities by session id, and the room each link was last put in.
#[derive(Resource, Default)]
pub struct Links {
    pub by_sid: HashMap<Sid, Entity>,
    room_of: HashMap<Sid, RoomId>,
}

/// One live zone's lightyear room and the entities mirroring its engine.
pub struct ZoneMirror {
    pub room: RoomId,
    pub entity: Entity,
    pub characters: HashMap<i32, Entity>,
    pub pets: HashMap<i32, Entity>,
    pub karts: HashMap<i32, Entity>,
}

#[derive(Resource, Default)]
pub struct Mirrors(pub HashMap<String, ZoneMirror>);

/// Disconnects due after a short delay, so the reason message (`kicked`) goes out first.
#[derive(Resource, Default)]
pub struct PendingUnlinks(Vec<(Entity, Instant, String)>);

/// Tick timing, for the startup report and the tests.
#[derive(Resource, Default)]
pub struct TickStats {
    pub frames: u64,
    pub busy: Duration,
}

pub struct NetPlugin;

impl Plugin for NetPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(RoomPlugin)
            .init_resource::<Links>()
            .init_resource::<Mirrors>()
            .init_resource::<PendingUnlinks>()
            .init_resource::<TickStats>()
            .add_observer(on_link)
            .add_observer(on_connected)
            .add_observer(on_disconnected)
            .add_systems(
                Update,
                (inbound, receive_commands, tick, mirror, deliver, unlink_due).chain(),
            );
    }
}

/// A new link: it receives replication (but no zone's entities until it is in a room).
fn on_link(trigger: On<Add<LinkOf>>, mut commands: Commands) {
    commands
        .entity(trigger.entity)
        .insert((ReplicationSender, Rooms::default()));
}

/// The netcode token's user data: `user\0zone\0arrive`, NUL-padded — written by `/rs/connect-token`
/// after it checked a session, readable only by this server.
pub fn parse_user_data(data: &[u8]) -> Option<(String, Option<String>, bool)> {
    let end = data.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
    let text = std::str::from_utf8(&data[..end]).ok()?;
    let mut parts = text.split('\0');
    let user = parts.next().filter(|u| !u.is_empty())?.to_owned();
    let zone = parts.next().filter(|z| !z.is_empty()).map(str::to_owned);
    let arrive = parts.next() == Some("1");
    Some((user, zone, arrive))
}

/// A client finished connecting: WHO it is comes from the token, never from the client.
fn on_connected(
    trigger: On<Add<Connected>>,
    ids: Query<(&RemoteId, Option<&TokenUserData>), With<ClientOf>>,
    mut world: ResMut<WorldRes>,
    mut links: ResMut<Links>,
    mut commands: Commands,
) {
    let Ok((remote, data)) = ids.get(trigger.entity) else {
        return;
    };
    let Some((user, zone, arrive)) = data.and_then(|d| parse_user_data(&d.0)) else {
        warn!(
            "{:?}: connected without an account in its token — dropping it",
            remote.0
        );
        commands.trigger(lightyear::link::Unlink {
            entity: trigger.entity,
            reason: lightyear::link::UnlinkReason::UserRequested(Some("no account".into())),
        });
        return;
    };
    let sid = trigger.entity.to_bits();
    links.by_sid.insert(sid, trigger.entity);
    info!("{user} connected ({:?})", remote.0);
    world.w().connect(sid, &user, zone.as_deref(), arrive);
}

fn on_disconnected(trigger: On<Add<Disconnected>>, mut world: ResMut<WorldRes>, mut links: ResMut<Links>) {
    let sid = trigger.entity.to_bits();
    if links.by_sid.remove(&sid).is_some() {
        links.room_of.remove(&sid);
        world.w().disconnect(sid);
    }
}

/// The control bus and the agent feed, drained every frame.
fn inbound(mut world: ResMut<WorldRes>, mut rx: ResMut<Inbound>) {
    loop {
        match rx.bus.try_recv() {
            Ok(e) => world.w().control(e),
            Err(broadcast::error::TryRecvError::Lagged(n)) => {
                warn!("control bus lagged by {n} events — re-reading");
                world.w().resync();
            }
            Err(_) => break,
        }
    }
    if let Some(feed) = rx.feed.as_mut() {
        // Bounded per frame so a flood of agent events cannot starve the tick.
        for _ in 0..4096 {
            match feed.try_recv() {
                Ok(fe) => world.w().feed(fe),
                Err(_) => break,
            }
        }
    }
}

type CommandQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Option<&'static mut MessageReceiver<ClientCommand>>,
        Option<&'static mut MessageReceiver<KartControl>>,
    ),
    With<ClientOf>,
>;

fn receive_commands(mut q: CommandQuery, mut world: ResMut<WorldRes>, links: Res<Links>) {
    for (e, cmd, kart) in &mut q {
        let sid = e.to_bits();
        if !links.by_sid.contains_key(&sid) {
            continue;
        }
        if let Some(mut rx) = cmd {
            for m in rx.receive() {
                world.w().command(sid, &m.0);
            }
        }
        if let Some(mut rx) = kart {
            // Only the newest matters.
            if let Some(m) = rx.receive().last() {
                let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&m.0) else {
                    continue;
                };
                if let serde_json::Value::Object(o) = &mut v {
                    o.insert("type".into(), "kartInput".into());
                    world.w().command(sid, &v.to_string());
                }
            }
        }
    }
}

fn tick(time: Res<Time<Real>>, mut world: ResMut<WorldRes>, mut stats: ResMut<TickStats>) {
    let started = Instant::now();
    world.w().tick(time.delta_secs_f64().min(0.25));
    stats.frames += 1;
    stats.busy += started.elapsed();
}

/// Write `v` into `c` only when it differs — the change that replication sees.
fn put<T: Component<Mutability = bevy::ecs::component::Mutable> + PartialEq>(c: &mut Mut<T>, v: T) {
    if **c != v {
        **c = v;
    }
}

type PawnQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut PawnPos,
        &'static mut Pawn,
        Option<&'static mut Character>,
        Option<&'static mut CharacterInfo>,
        Option<&'static mut pa_proto::Pet>,
        Option<&'static mut pa_proto::Kart>,
    ),
>;

type ZoneQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Race,
        &'static mut FurnitureOn,
        &'static mut Slicks,
        &'static mut TvScreens,
    ),
    With<ZoneEntity>,
>;

/// Mirror every live zone into its entities, and every session's link into its zone's room.
#[allow(clippy::too_many_arguments)] // a Bevy system's parameters are its dependencies
fn mirror(
    mut world: ResMut<WorldRes>,
    mut mirrors: ResMut<Mirrors>,
    mut rooms: ResMut<RoomAllocator>,
    mut links: ResMut<Links>,
    mut pawns: PawnQuery,
    mut zone_q: ZoneQuery,
    mut commands: Commands,
) {
    let w = world.w();
    let now = crate::world::now_ms();
    // Zones that closed: their entities go (despawning them on every client that saw them).
    mirrors.0.retain(|id, m| {
        if w.zones.contains_key(id) {
            return true;
        }
        for e in m.characters.values().chain(m.pets.values()).chain(m.karts.values()) {
            commands.entity(*e).try_despawn();
        }
        commands.entity(m.entity).try_despawn();
        false
    });
    let ids: Vec<String> = w.zones.keys().cloned().collect();
    for id in ids {
        let m = mirrors.0.entry(id.clone()).or_insert_with(|| {
            let room = rooms.allocate();
            let entity = commands
                .spawn((
                    Name::new(format!("zone {id}")),
                    ZoneEntity { zone: id.clone() },
                    Race::default(),
                    FurnitureOn::default(),
                    Slicks::default(),
                    TvScreens::default(),
                    Replicate::to_clients(NetworkTarget::All),
                    Rooms::single(room),
                ))
                .id();
            ZoneMirror {
                room,
                entity,
                characters: HashMap::new(),
                pets: HashMap::new(),
                karts: HashMap::new(),
            }
        });
        let room = m.room;
        let Some(zone) = w.zones.get_mut(&id) else { continue };

        // Characters.
        let ids: Vec<i32> = zone.os.characters.keys().copied().collect();
        for cid in &ids {
            let Some((pos, pawn, ch, info)) = crate::sync::character(zone, *cid, now) else {
                continue;
            };
            match m.characters.get(cid).and_then(|e| pawns.get_mut(*e).ok()) {
                Some((mut p, mut pw, c, i, _, _)) => {
                    put(&mut p, pos);
                    put(&mut pw, pawn);
                    if let Some(mut c) = c {
                        put(&mut c, ch);
                    }
                    if let Some(mut i) = i {
                        put(&mut i, info);
                    }
                }
                None if !m.characters.contains_key(cid) => {
                    let e = commands
                        .spawn((
                            pos,
                            pawn,
                            ch,
                            info,
                            Replicate::to_clients(NetworkTarget::All),
                            InterpolationTarget::to_clients(NetworkTarget::All),
                            Rooms::single(room),
                        ))
                        .id();
                    m.characters.insert(*cid, e);
                }
                None => {} // spawned this frame, the command is not applied yet
            }
        }
        retain_live(&mut m.characters, |k| zone.os.characters.contains_key(k), &mut commands);

        // Pets.
        let ids: Vec<i32> = zone.os.pets.keys().copied().collect();
        for pid in &ids {
            let Some((pos, pawn, pet)) = crate::sync::pet(zone, *pid) else {
                continue;
            };
            match m.pets.get(pid).and_then(|e| pawns.get_mut(*e).ok()) {
                Some((mut p, mut pw, _, _, pt, _)) => {
                    put(&mut p, pos);
                    put(&mut pw, pawn);
                    if let Some(mut pt) = pt {
                        put(&mut pt, pet);
                    }
                }
                None if !m.pets.contains_key(pid) => {
                    let e = commands
                        .spawn((
                            pos,
                            pawn,
                            pet,
                            Replicate::to_clients(NetworkTarget::All),
                            InterpolationTarget::to_clients(NetworkTarget::All),
                            Rooms::single(room),
                        ))
                        .id();
                    m.pets.insert(*pid, e);
                }
                None => {}
            }
        }
        retain_live(&mut m.pets, |k| zone.os.pets.contains_key(k), &mut commands);

        // Karts.
        let ids: Vec<i32> = zone.os.karts.keys().copied().collect();
        for kid in &ids {
            let Some((pos, pawn, kart)) = crate::sync::kart(zone, *kid) else {
                continue;
            };
            match m.karts.get(kid).and_then(|e| pawns.get_mut(*e).ok()) {
                Some((mut p, mut pw, _, _, _, k)) => {
                    put(&mut p, pos);
                    put(&mut pw, pawn);
                    if let Some(mut k) = k {
                        put(&mut k, kart);
                    }
                }
                None if !m.karts.contains_key(kid) => {
                    let e = commands
                        .spawn((
                            pos,
                            pawn,
                            kart,
                            Replicate::to_clients(NetworkTarget::All),
                            InterpolationTarget::to_clients(NetworkTarget::All),
                            Rooms::single(room),
                        ))
                        .id();
                    m.karts.insert(*kid, e);
                }
                None => {}
            }
        }
        retain_live(&mut m.karts, |k| zone.os.karts.contains_key(k), &mut commands);

        // The zone entity.
        if let Ok((mut race, mut on, mut slicks, mut tv)) = zone_q.get_mut(m.entity) {
            put(&mut race, crate::sync::race(zone));
            if on.0 != zone.os.furniture_on_uids {
                on.0 = zone.os.furniture_on_uids.clone();
            }
            put(&mut slicks, crate::sync::slicks(zone));
            if tv.0 != zone.tv_screens {
                tv.0 = zone.tv_screens.clone();
            }
        }
    }

    // Links into the room of the zone their session stands in.
    let sids: Vec<Sid> = links.by_sid.keys().copied().collect();
    for sid in sids {
        let want = w
            .sessions
            .get(&sid)
            .and_then(|s| s.zone.as_ref())
            .and_then(|z| mirrors.0.get(z))
            .map(|m| m.room);
        if links.room_of.get(&sid).copied() == want {
            continue;
        }
        let Some(&e) = links.by_sid.get(&sid) else { continue };
        match want {
            Some(r) => {
                commands.entity(e).insert(Rooms::single(r));
                links.room_of.insert(sid, r);
            }
            None => {
                commands.entity(e).insert(Rooms::default());
                links.room_of.remove(&sid);
            }
        }
    }
}

fn retain_live(map: &mut HashMap<i32, Entity>, live: impl Fn(&i32) -> bool, commands: &mut Commands) {
    map.retain(|k, e| {
        if live(k) {
            return true;
        }
        commands.entity(*e).try_despawn();
        false
    });
}

/// Hand the outbox to the links.
fn deliver(
    mut world: ResMut<WorldRes>,
    links: Res<Links>,
    mut senders: Query<(
        &mut MessageSender<ServerEvent>,
        &mut MessageSender<ZoneLoaded>,
        &mut MessageSender<CatalogLoaded>,
    )>,
    mut pending: ResMut<PendingUnlinks>,
) {
    let out = std::mem::take(&mut world.w().out);
    for (sid, msg) in out {
        let Some(&e) = links.by_sid.get(&sid) else { continue };
        let Ok((mut ev, mut zl, mut cat)) = senders.get_mut(e) else {
            continue;
        };
        match msg {
            Out::Event(v) => ev.send::<Reliable>(ServerEvent(v.to_string())),
            Out::ZoneLoaded { zone, layout } => zl.send::<Reliable>(ZoneLoaded {
                zone,
                layout: Arc::unwrap_or_clone(layout),
            }),
            Out::Catalog(c) => cat.send::<Reliable>(CatalogLoaded {
                catalog: Arc::unwrap_or_clone(c),
            }),
            Out::Disconnect(reason) => pending.0.push((e, Instant::now() + Duration::from_millis(250), reason)),
        }
    }
}

fn unlink_due(mut pending: ResMut<PendingUnlinks>, mut commands: Commands) {
    let now = Instant::now();
    pending.0.retain(|(e, at, reason)| {
        if *at > now {
            return true;
        }
        commands.trigger(lightyear::link::Unlink {
            entity: *e,
            reason: lightyear::link::UnlinkReason::UserRequested(Some(reason.clone())),
        });
        false
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_data_carries_account_zone_and_arrival() {
        let mut d = [0u8; 256];
        let s = b"ann\0race\x001";
        d[..s.len()].copy_from_slice(s);
        assert_eq!(parse_user_data(&d), Some(("ann".into(), Some("race".into()), true)));
        let mut d = [0u8; 256];
        d[..3].copy_from_slice(b"bob");
        assert_eq!(parse_user_data(&d), Some(("bob".into(), None, false)));
        assert_eq!(parse_user_data(&[0u8; 256]), None);
    }
}
