//! The menu's World page (`larp_game::settings::Target::World`): the
//! game's weather and clock, a vehicle spawn, and actions on the player
//! and their vehicle, by the title's own code (`larp_game::hooks::WorldNatives`).
//!
//! The menu only queues a request ([`from_menu`]); the title's update
//! thread takes the queue at the start of its next in-game tick ([`tick`],
//! from `apps/larp` `hooks.rs` `ingame_ticking`) and calls the title there,
//! the thread its scripts and cheats run on. With nothing asked a tick
//! costs one atomic load. Nothing is kept up: what the game undoes (an
//! invincible player who dies) is picked again.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use larp_game::hooks::{Function, Native, WorldNatives};
use larp_game::settings::{CLOCK_TIMES, TIME_SCALES, WEATHERS, World};

/// How long a weather change takes, in seconds (as the title's scripts ask).
const TRANSITION_SECONDS: f32 = 5.0;

/// One thing asked of the game.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Ask {
    /// A weather type's hash, or `None` for the title's own weather back.
    Weather(Option<u32>),
    WeatherFrozen(bool),
    ClockAt(i32, i32),
    ClockShift(i32),
    ClockPaused(bool),
    /// A model's key.
    Spawn(u64),
    Repair,
    Clean,
    Upright,
    Fuel,
    Nitro,
    Boost,
    VehicleInvincible(bool),
    BulletproofTyres(bool),
    Seatbelt(bool),
    Heal,
    RefillAmmo,
    Invincible(bool),
    NoRagdoll(bool),
    InfiniteAmmo(bool),
    InfiniteStamina(bool),
    /// A wanted level, 0 cleared.
    Wanted(i32),
    NeverWanted(bool),
    TimeScale(f32),
}

/// The game's own most wanted level, kept while "never wanted" holds it
/// at 0 (-1: not held).
static MAX_WANTED: AtomicI32 = AtomicI32::new(-1);

/// The push forward's speed, in m/s (about 110 km/h).
const BOOST_SPEED: f32 = 30.0;

static QUEUE: Mutex<VecDeque<Ask>> = Mutex::new(VecDeque::new());
/// The queue has something, or a spawn's clean-up is due: the one thing a
/// tick reads while neither.
static PENDING: AtomicBool = AtomicBool::new(false);
/// Ticks until a spawned vehicle's clean-up (0: none due). Read only on the
/// update thread.
static CLEAN_IN: AtomicU32 = AtomicU32::new(0);
/// A spawn makes its vehicle once the model streams in: the clean-up waits
/// about a second and a half (as CptnTrainer's).
const CLEAN_AFTER: u32 = 90;
/// Looks again this many ticks later while the vehicle is not there yet
/// (a model streamed in slowly), up to [`CLEAN_TRIES`] times.
const CLEAN_AGAIN: u32 = 60;
const CLEAN_TRIES: u32 = 4;
/// The looks left for the current spawn's clean-up. Update thread only.
static CLEAN_LEFT: AtomicU32 = AtomicU32::new(0);
/// How far from the player the spawned vehicle is looked for, in metres
/// (the spawn puts it about 10 m ahead; the player may have moved).
const CLEAN_RADIUS: f32 = 40.0;

/// What was found in the image: each handler's address, 0 where this build
/// has none or its code is not the table's.
#[derive(Default)]
struct Found {
    set_weather_type: usize,
    clear_override_weather: usize,
    clear_weather_type_persist: usize,
    set_weather_type_frozen: usize,
    set_clock_time: usize,
    get_clock_hours: usize,
    get_clock_minutes: usize,
    pause_clock: usize,
    player_ped_id: usize,
    get_players_last_vehicle: usize,
    set_vehicle_fixed: usize,
    set_vehicle_dirt_level: usize,
    place_entity_on_ground_properly: usize,
    set_entity_invincible: usize,
    set_ped_can_ragdoll: usize,
    set_ped_infinite_ammo_clip: usize,
    clear_player_wanted_level: usize,
    get_entity_coords: usize,
    get_closest_vehicle: usize,
    set_vehicle_doors_locked: usize,
    set_vehicle_doors_locked_for_ped: usize,
    set_vehicle_influences_wanted_level: usize,
    set_vehicle_is_stolen: usize,
    set_vehicle_tyres_can_burst: usize,
    set_petrol_level_fraction: usize,
    set_nitrous_level: usize,
    set_vehicle_forward_speed: usize,
    set_ped_can_be_knocked_off_vehicle: usize,
    refill_ammo_in_current_ped_weapon: usize,
    set_stamina_depletion_multiplier: usize,
    set_player_wanted_level: usize,
    set_time_scale: usize,
    get_max_wanted_level: usize,
    set_max_wanted_level: usize,
    set_police_ignore_player: usize,
    set_wanted_suppressed: usize,
    set_entity_coords: usize,
    set_entity_heading: usize,
    vehicle_spawn: usize,
    health_cheat: usize,
}

static FOUND: OnceLock<Found> = OnceLock::new();

/// The title's hash of a name (Jenkins one-at-a-time, lower case): weather
/// types.
pub const fn joaat(name: &str) -> u32 {
    let bytes = name.as_bytes();
    let mut h: u32 = 0;
    let mut i = 0;
    while i < bytes.len() {
        h = h.wrapping_add(bytes[i].to_ascii_lowercase() as u32);
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
        i += 1;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// A model's key: the low 64 bits (h1) of MurmurHash3_x64_128, seed 0, of
/// its lower-case name.
pub fn model_key(name: &str) -> u64 {
    const C1: u64 = 0x87C3_7B91_1142_53D5;
    const C2: u64 = 0x4CF5_AD43_2745_937F;
    fn fmix(mut k: u64) -> u64 {
        k ^= k >> 33;
        k = k.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
        k ^= k >> 33;
        k = k.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
        k ^ (k >> 33)
    }
    let data = name.to_ascii_lowercase().into_bytes();
    let (mut h1, mut h2) = (0u64, 0u64);
    let blocks = data.chunks_exact(16);
    let tail = blocks.remainder();
    for block in blocks {
        let k1 = u64::from_le_bytes(block[..8].try_into().unwrap());
        let k2 = u64::from_le_bytes(block[8..].try_into().unwrap());
        h1 ^= k1.wrapping_mul(C1).rotate_left(31).wrapping_mul(C2);
        h1 = h1.rotate_left(27).wrapping_add(h2).wrapping_mul(5).wrapping_add(0x52DC_E729);
        h2 ^= k2.wrapping_mul(C2).rotate_left(33).wrapping_mul(C1);
        h2 = h2.rotate_left(31).wrapping_add(h1).wrapping_mul(5).wrapping_add(0x3849_5AB5);
    }
    let mut k1 = 0u64;
    let mut k2 = 0u64;
    for (i, &b) in tail.iter().enumerate() {
        if i < 8 {
            k1 |= u64::from(b) << (8 * i);
        } else {
            k2 |= u64::from(b) << (8 * (i - 8));
        }
    }
    if tail.len() > 8 {
        h2 ^= k2.wrapping_mul(C2).rotate_left(33).wrapping_mul(C1);
    }
    if !tail.is_empty() {
        h1 ^= k1.wrapping_mul(C1).rotate_left(31).wrapping_mul(C2);
    }
    let len = data.len() as u64;
    h1 ^= len;
    h2 ^= len;
    h1 = h1.wrapping_add(h2);
    h2 = h2.wrapping_add(h1);
    h1 = fmix(h1);
    h2 = fmix(h2);
    h1.wrapping_add(h2)
}

/// The handler of `n` in the image at `base`, if its first bytes write the
/// native's hash (`mov rcx, imm64`, its error path).
///
/// # Safety
/// The image is mapped at `base` and `n` lies in it.
unsafe fn native_at(base: usize, name: &str, n: &Native) -> usize {
    let at = base + n.rva;
    // SAFETY: by the contract, readable code of the image.
    let code = unsafe { std::slice::from_raw_parts(at as *const u8, 0x100) };
    let mut pattern = [0x48, 0xB9, 0, 0, 0, 0, 0, 0, 0, 0];
    pattern[2..].copy_from_slice(&n.hash.to_le_bytes());
    if code.windows(pattern.len()).any(|w| w == pattern) {
        at
    } else {
        tracing::warn!("world: {name} at title+{:#x} is not the expected handler; what needs it does nothing", n.rva);
        0
    }
}

/// The function `f` in the image at `base`, if its first bytes are the
/// table's.
///
/// # Safety
/// As [`native_at`].
unsafe fn function_at(base: usize, name: &str, f: &Function) -> usize {
    let at = base + f.rva;
    // SAFETY: by the contract, readable code of the image.
    let code = unsafe { std::slice::from_raw_parts(at as *const u8, f.entry.len()) };
    if code == f.entry {
        at
    } else {
        tracing::warn!("world: {name} at title+{:#x} is not the expected code; what needs it does nothing", f.rva);
        0
    }
}

/// Finds what the World page calls in the image at `base` (`apps/larp`
/// `hooks.rs`).
///
/// # Safety
/// The table is for this exact image (its hash), mapped at `base`.
pub unsafe fn install(base: usize, w: &WorldNatives) {
    macro_rules! found {
        ($($native:ident),* ; $($function:ident),*) => {
            // SAFETY: the caller's image.
            Found {
                $($native: unsafe { native_at(base, stringify!($native), &w.$native) },)*
                $($function: unsafe { function_at(base, stringify!($function), &w.$function) },)*
            }
        };
    }
    let found = found!(
        set_weather_type, clear_override_weather, clear_weather_type_persist, set_weather_type_frozen,
        set_clock_time, get_clock_hours, get_clock_minutes, pause_clock, player_ped_id,
        get_players_last_vehicle, set_vehicle_fixed, set_vehicle_dirt_level, place_entity_on_ground_properly,
        set_entity_invincible, set_ped_can_ragdoll, set_ped_infinite_ammo_clip, clear_player_wanted_level,
        get_entity_coords, get_closest_vehicle, set_vehicle_doors_locked, set_vehicle_doors_locked_for_ped,
        set_vehicle_influences_wanted_level, set_vehicle_is_stolen, set_vehicle_tyres_can_burst,
        set_petrol_level_fraction, set_nitrous_level, set_vehicle_forward_speed, set_ped_can_be_knocked_off_vehicle,
        refill_ammo_in_current_ped_weapon, set_stamina_depletion_multiplier, set_player_wanted_level, set_time_scale,
        get_max_wanted_level, set_max_wanted_level, set_police_ignore_player, set_wanted_suppressed,
        set_entity_coords, set_entity_heading;
        vehicle_spawn, health_cheat
    );
    let _ = FOUND.set(found);
}

/// Whether the World page is wanted: `LARP_WORLD_MENU=1` (off by default).
/// Off, the menu has no World page and nothing of the title is looked up.
/// The benchmark spot (`LARP_BENCH_AT`) and the position log (`LARP_WHERE`)
/// need the same calls, so either turns the lookup on too.
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("LARP_WORLD_MENU")
            .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"))
            || bench().is_some()
            || where_every().is_some()
    })
}

/// The benchmark spot: the same place, facing, clock and weather at every
/// run, so frame rates of two builds compare.
///
/// `LARP_BENCH_AT=x,y,z[,heading]` (metres, degrees), with
/// `LARP_BENCH_CLOCK=hh:mm` (default 12:00, the clock then stopped),
/// `LARP_BENCH_WEATHER=<type>` (default `extrasunny`, then frozen) and
/// `LARP_BENCH_DELAY_S` (default 20: seconds after the first in-game tick
/// once the pipelines' hold is over). The player is made invincible and
/// never wanted, put at the spot, and put there again 5 s later (the
/// ground streamed in by then); the place read back is logged. Scripted
/// input can be timed from then (`b<seconds>`, `LARP_INPUT_SCRIPT`).
/// `LARP_BENCH_FREEZE=<from>,<to>` (seconds after that): the game's time
/// scale 0 between them, traffic and pedestrians still, for screenshots
/// two runs can be compared by; 1 again after.
struct Bench {
    at: [f32; 3],
    heading: Option<f32>,
    clock: (i32, i32),
    weather: u32,
    delay: Duration,
    freeze: Option<(Duration, Duration)>,
}

fn bench() -> Option<&'static Bench> {
    static BENCH: OnceLock<Option<Bench>> = OnceLock::new();
    BENCH
        .get_or_init(|| {
            let spot = std::env::var("LARP_BENCH_AT").ok()?;
            let n: Vec<f32> = spot.split(',').filter_map(|v| v.trim().parse().ok()).collect();
            if n.len() < 3 {
                tracing::warn!("world: LARP_BENCH_AT={spot:?} is not x,y,z[,heading]: no benchmark spot");
                return None;
            }
            let clock = std::env::var("LARP_BENCH_CLOCK")
                .ok()
                .and_then(|c| {
                    let (h, m) = c.trim().split_once(':')?;
                    Some((h.parse::<i32>().ok()?.rem_euclid(24), m.parse::<i32>().ok()?.clamp(0, 59)))
                })
                .unwrap_or((12, 0));
            let weather = joaat(std::env::var("LARP_BENCH_WEATHER").as_deref().unwrap_or("extrasunny").trim());
            let delay = std::env::var("LARP_BENCH_DELAY_S")
                .ok()
                .and_then(|s| s.trim().parse::<f64>().ok())
                .and_then(|s| Duration::try_from_secs_f64(s.max(0.0)).ok())
                .unwrap_or(Duration::from_secs(20));
            let freeze = std::env::var("LARP_BENCH_FREEZE").ok().and_then(|v| {
                let (a, b) = v.trim().split_once(',')?;
                let a = Duration::try_from_secs_f64(a.trim().parse::<f64>().ok()?.max(0.0)).ok()?;
                let b = Duration::try_from_secs_f64(b.trim().parse::<f64>().ok()?.max(0.0)).ok()?;
                (b > a).then_some((a, b))
            });
            Some(Bench { at: [n[0], n[1], n[2]], heading: n.get(3).copied(), clock, weather, delay, freeze })
        })
        .as_ref()
}

/// The freeze window's steps: 0 before it, 1 in it, 2 after.
static FREEZE_STEP: AtomicU32 = AtomicU32::new(0);

/// `LARP_BENCH_FREEZE`'s time scale: 0 once its window opens, 1 once it closes.
fn bench_freeze(f: &Found, b: &Bench) {
    let (Some((from, to)), Some(since)) = (b.freeze, since_bench()) else { return };
    if f.set_time_scale == 0 {
        return;
    }
    let step = FREEZE_STEP.load(Ordering::Relaxed);
    let (want, scale) = match step {
        0 if since >= from => (1, 0.0f32),
        1 if since >= to => (2, 1.0f32),
        _ => return,
    };
    // SAFETY: SET_TIME_SCALE's handler reads one f32 cell and writes the
    // game's globals (no script thread read).
    unsafe { call(f.set_time_scale, &[u64::from(scale.to_bits())]) };
    FREEZE_STEP.store(want, Ordering::Relaxed);
    tracing::info!("bench: time scale {scale} ({:.1} s after the spot)", since.as_secs_f64());
}

/// The benchmark's steps: 0 none taken, 1 the spot taken once, 2 taken
/// again and read back (done).
static BENCH_STEP: AtomicU32 = AtomicU32::new(0);
/// The first in-game tick after the pipelines' hold, and the moment of
/// each benchmark step.
static FIRST_TICK: OnceLock<Instant> = OnceLock::new();
static BENCH_FIRST: OnceLock<Instant> = OnceLock::new();
static BENCH_DONE: OnceLock<Instant> = OnceLock::new();

/// How long ago the benchmark spot was taken for good; `None` before.
pub fn since_bench() -> Option<Duration> {
    BENCH_DONE.get().map(Instant::elapsed)
}

/// `LARP_WHERE=<seconds>` (`1` alone: every 5 s): the player's place
/// logged that often, to choose a benchmark spot.
fn where_every() -> Option<Duration> {
    static EVERY: OnceLock<Option<Duration>> = OnceLock::new();
    *EVERY.get_or_init(|| {
        let v = std::env::var("LARP_WHERE").ok()?;
        let s = v.trim().parse::<f64>().ok().filter(|s| *s > 0.0)?;
        let s = if s == 1.0 { 5.0 } else { s };
        Duration::try_from_secs_f64(s).ok()
    })
}

/// A place's two cells: x and y, then z and 0.
fn place_cells(at: [f32; 3]) -> [u64; 2] {
    let x = u64::from(at[0].to_bits());
    let y = u64::from(at[1].to_bits());
    let z = u64::from(at[2].to_bits());
    [x | (y << 32), z]
}

/// The place in two cells, as GET_ENTITY_COORDS gives it.
fn cells_place(r: [u64; 4]) -> [f32; 3] {
    [f32::from_bits(r[0] as u32), f32::from_bits((r[0] >> 32) as u32), f32::from_bits(r[1] as u32)]
}

/// The player's place, if there is a player.
///
/// # Safety
/// As [`call`], with the handlers of `f`.
unsafe fn player_place(f: &Found) -> Option<[f32; 3]> {
    if f.get_entity_coords == 0 {
        return None;
    }
    // SAFETY: as this function's contract.
    unsafe {
        let p = entity(call(f.player_ped_id, &[]))?;
        Some(cells_place(call(f.get_entity_coords, &[p[0], p[1], 1])))
    }
}

/// The benchmark's and the position log's part of a tick.
///
/// # Safety
/// On the title's update thread, with the handlers of `f`.
unsafe fn bench_tick(f: &Found) {
    if larp_gpu::pipeline::holding_input() {
        return;
    }
    let first = *FIRST_TICK.get_or_init(Instant::now);
    if let Some(every) = where_every() {
        static LAST: Mutex<Option<Instant>> = Mutex::new(None);
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_none_or(|l| l.elapsed() >= every) {
            *last = Some(Instant::now());
            // SAFETY: as this function's contract.
            if let Some(p) = unsafe { player_place(f) } {
                tracing::info!("where: {:.2},{:.2},{:.2} (LARP_BENCH_AT takes this, a heading after it)", p[0], p[1], p[2]);
            }
        }
    }
    let Some(b) = bench() else { return };
    let step = BENCH_STEP.load(Ordering::Relaxed);
    if step >= 2 {
        bench_freeze(f, b);
        return;
    }
    if f.set_entity_coords == 0 {
        if BENCH_STEP.swap(2, Ordering::Relaxed) < 2 {
            tracing::warn!("bench: no SET_ENTITY_COORDS handler in this build: no benchmark spot");
        }
        return;
    }
    let due = match step {
        0 => first.elapsed() >= b.delay,
        _ => BENCH_FIRST.get().is_some_and(|t| t.elapsed() >= Duration::from_secs(5)),
    };
    if !due {
        return;
    }
    // SAFETY: as this function's contract, each call with its native's
    // arguments.
    unsafe {
        let Some(p) = entity(call(f.player_ped_id, &[])) else { return };
        if step == 0 {
            let _ = run(f, Ask::Invincible(true));
            let _ = run(f, Ask::NeverWanted(true));
            call(f.set_weather_type, &[u64::from(b.weather), 0, 1, 1, u64::from(0.5f32.to_bits()), 0, 0]);
            call(f.set_weather_type_frozen, &[1]);
        }
        // Set at both steps, never paused: PAUSE_CLOCK reads its caller's
        // script thread (null outside one, a crash from this tick); the
        // clock moves the same few minutes in every run.
        call(f.set_clock_time, &[b.clock.0 as u64, b.clock.1 as u64, 0, 1]);
        let at = place_cells(b.at);
        call(f.set_entity_coords, &[p[0], p[1], at[0], at[1], 0, 0, 0, 0]);
        if let Some(h) = b.heading {
            call(f.set_entity_heading, &[p[0], p[1], u64::from(h.to_bits())]);
        }
        if step == 0 {
            let _ = BENCH_FIRST.set(Instant::now());
            BENCH_STEP.store(1, Ordering::Relaxed);
            tracing::info!(
                "bench: spot {:?} heading {:?}, clock {:02}:{:02}, weather {:#010x} frozen; again in 5 s",
                b.at,
                b.heading,
                b.clock.0,
                b.clock.1,
                b.weather
            );
        } else {
            let got = player_place(f);
            let _ = BENCH_DONE.set(Instant::now());
            BENCH_STEP.store(2, Ordering::Relaxed);
            tracing::info!("bench: spot taken; the player reads back at {got:?} (asked {:?})", b.at);
        }
    }
}

/// Whether this build has the World page's calls.
pub fn available() -> bool {
    FOUND.get().is_some_and(|f| f.set_weather_type != 0)
}

/// A line for the menu: empty, or why the page does nothing.
pub fn status() -> String {
    if available() { String::new() } else { "not available in this game build".to_owned() }
}

/// A choice of a World option (`None`: its default), from the menu:
/// queued for the next in-game tick.
pub fn from_menu(what: World, value: Option<f64>) {
    let index = value.map(|v| v as usize);
    let on = value == Some(1.0);
    let ask = match what {
        World::Weather => Ask::Weather(index.and_then(|i| WEATHERS.get(i)).map(|name| joaat(name))),
        World::WeatherFrozen => Ask::WeatherFrozen(on),
        World::Clock => match index {
            Some(i) if i < CLOCK_TIMES.len() => Ask::ClockAt(CLOCK_TIMES[i].0, CLOCK_TIMES[i].1),
            Some(i) if i == CLOCK_TIMES.len() => Ask::ClockShift(1),
            Some(_) => Ask::ClockShift(-1),
            None => return,
        },
        World::ClockPaused => Ask::ClockPaused(on),
        World::Spawn => match index.and_then(|i| larp_game::vehicles::VEHICLES.get(i)) {
            Some(v) => Ask::Spawn(model_key(v.model)),
            None => return,
        },
        World::Vehicle => match index {
            Some(0) => Ask::Repair,
            Some(1) => Ask::Clean,
            Some(2) => Ask::Upright,
            Some(3) => Ask::Fuel,
            Some(4) => Ask::Nitro,
            Some(5) => Ask::Boost,
            _ => return,
        },
        World::VehicleInvincible => Ask::VehicleInvincible(on),
        World::BulletproofTyres => Ask::BulletproofTyres(on),
        World::Seatbelt => Ask::Seatbelt(on),
        World::Player => match index {
            Some(0) => Ask::Heal,
            Some(1) => Ask::RefillAmmo,
            _ => return,
        },
        World::InfiniteStamina => Ask::InfiniteStamina(on),
        World::Wanted => match index {
            Some(level) => Ask::Wanted(level.min(5) as i32),
            None => return,
        },
        World::NeverWanted => Ask::NeverWanted(on),
        World::TimeScale => Ask::TimeScale(index.and_then(|i| TIME_SCALES.get(i)).copied().unwrap_or(1.0)),
        World::Invincible => Ask::Invincible(on),
        World::NoRagdoll => Ask::NoRagdoll(on),
        World::InfiniteAmmo => Ask::InfiniteAmmo(on),
    };
    QUEUE.lock().unwrap_or_else(|e| e.into_inner()).push_back(ask);
    PENDING.store(true, Ordering::Release);
}

/// A native's call context, as its handler reads it.
#[repr(C)]
struct Context {
    args: *mut u64,
    result: *mut u64,
    count: i32,
    /// Room for what other handlers keep after the count.
    rest: [u32; 23],
}

/// Argument or result cells, 16-byte aligned (an entity's two cells are
/// moved as one 16-byte value).
#[repr(C, align(16))]
struct Cells([u64; 8]);

/// Calls the handler at `at` with `args`; its first four result cells.
/// Nothing for a handler this build lacks (0).
///
/// # Safety
/// `at` is a native's handler that takes `args`, on the title's update
/// thread.
unsafe fn call(at: usize, args: &[u64]) -> [u64; 4] {
    if at == 0 {
        return [0; 4];
    }
    let mut cells = Cells([0; 8]);
    let n = args.len().min(8);
    cells.0[..n].copy_from_slice(&args[..n]);
    let mut result = Cells([0; 8]);
    let mut context = Context { args: cells.0.as_mut_ptr(), result: result.0.as_mut_ptr(), count: n as i32, rest: [0; 23] };
    // SAFETY: by the contract, a handler of this type.
    let handler: extern "system" fn(*mut Context) = unsafe { std::mem::transmute(at) };
    handler(&mut context);
    [result.0[0], result.0[1], result.0[2], result.0[3]]
}

/// An entity's two cells, `None` for no entity.
fn entity(r: [u64; 4]) -> Option<[u64; 2]> {
    (r[0] != 0).then_some([r[0], r[1]])
}

/// At the start of an in-game tick, on the title's update thread: what was
/// asked, if anything.
pub fn tick() {
    if bench().is_some() || where_every().is_some() {
        if let Some(found) = FOUND.get() {
            // SAFETY: the update thread, with the handlers `install` found.
            unsafe { bench_tick(found) };
        }
    }
    if !PENDING.load(Ordering::Relaxed) {
        return;
    }
    let Some(found) = FOUND.get() else { return };
    let clean_in = CLEAN_IN.load(Ordering::Relaxed);
    if clean_in > 0 {
        CLEAN_IN.store(clean_in - 1, Ordering::Relaxed);
        if clean_in == 1 {
            // SAFETY: as below.
            match unsafe { clean_spawned(found) } {
                Ok(what) => tracing::info!("world: {what}"),
                Err(why) => {
                    let left = CLEAN_LEFT.load(Ordering::Relaxed);
                    if left > 0 {
                        CLEAN_LEFT.store(left - 1, Ordering::Relaxed);
                        CLEAN_IN.store(CLEAN_AGAIN, Ordering::Relaxed);
                    } else {
                        tracing::info!("world: spawn clean-up not done: {why}");
                    }
                }
            }
        }
    }
    // Never waits for the menu's thread: a queue it holds now is taken next tick.
    let Ok(mut queue) = QUEUE.try_lock() else { return };
    let asks: Vec<Ask> = queue.drain(..).collect();
    PENDING.store(CLEAN_IN.load(Ordering::Relaxed) > 0, Ordering::Release);
    drop(queue);
    for ask in asks {
        // SAFETY: the handlers `install` found, on the update thread, with
        // the arguments each takes (`larp_game::hooks::WorldNatives`).
        match unsafe { run(found, ask) } {
            Ok(what) => tracing::info!("world: {what}"),
            Err(why) => tracing::info!("world: {ask:?} not done: {why}"),
        }
    }
}

/// Does `ask`.
///
/// # Safety
/// As [`call`], with the handlers of `f`.
unsafe fn run(f: &Found, ask: Ask) -> Result<String, &'static str> {
    const TRUE: u64 = 1;
    // SAFETY: as this function's contract; both take no arguments.
    let ped = || entity(unsafe { call(f.player_ped_id, &[]) }).ok_or("no player");
    let vehicle = || entity(unsafe { call(f.get_players_last_vehicle, &[]) }).ok_or("no vehicle of the player's");
    // SAFETY: as this function's contract, each call with its native's
    // arguments.
    unsafe {
        Ok(match ask {
            Ask::Weather(Some(hash)) => {
                // hash, at once, persist, transition, seconds, two flags off
                // (as the title's scripts pass them for a timed change).
                call(f.set_weather_type, &[u64::from(hash), 0, 1, 1, u64::from(TRANSITION_SECONDS.to_bits()), 0, 0]);
                format!("weather {hash:#010x} ({TRANSITION_SECONDS} s)")
            }
            Ask::Weather(None) => {
                call(f.clear_override_weather, &[]);
                call(f.clear_weather_type_persist, &[]);
                call(f.set_weather_type_frozen, &[0]);
                "the game's own weather back".to_owned()
            }
            Ask::WeatherFrozen(on) => {
                call(f.set_weather_type_frozen, &[u64::from(on)]);
                format!("weather frozen: {on}")
            }
            Ask::ClockAt(h, m) => {
                call(f.set_clock_time, &[h as u64, m as u64, 0, TRUE]);
                format!("clock {h:02}:{m:02}")
            }
            Ask::ClockShift(by) => {
                if f.get_clock_hours == 0 || f.get_clock_minutes == 0 {
                    return Err("the clock's natives are missing");
                }
                let h = call(f.get_clock_hours, &[])[0] as i32;
                let m = call(f.get_clock_minutes, &[])[0] as i32;
                let to = (h + by).rem_euclid(24);
                call(f.set_clock_time, &[to as u64, m as u64, 0, TRUE]);
                format!("clock {h:02}:{m:02} -> {to:02}:{m:02}")
            }
            Ask::ClockPaused(on) => {
                call(f.pause_clock, &[u64::from(on)]);
                format!("clock stopped: {on}")
            }
            Ask::Spawn(key) => {
                if f.vehicle_spawn == 0 {
                    return Err("the vehicle spawn is missing");
                }
                ped()?;
                let spawn: extern "system" fn(u64) = std::mem::transmute(f.vehicle_spawn);
                spawn(key);
                CLEAN_IN.store(CLEAN_AFTER, Ordering::Relaxed);
                CLEAN_LEFT.store(CLEAN_TRIES, Ordering::Relaxed);
                PENDING.store(true, Ordering::Release);
                format!("vehicle {key:#018x} asked of the game's spawn")
            }
            Ask::Repair => {
                let v = vehicle()?;
                call(f.set_vehicle_fixed, &v);
                call(f.set_vehicle_dirt_level, &[v[0], v[1], 0]);
                "vehicle repaired".to_owned()
            }
            Ask::Clean => {
                let v = vehicle()?;
                call(f.set_vehicle_dirt_level, &[v[0], v[1], 0]);
                "vehicle cleaned".to_owned()
            }
            Ask::Upright => {
                let v = vehicle()?;
                call(f.place_entity_on_ground_properly, &[v[0], v[1], TRUE]);
                "vehicle set upright".to_owned()
            }
            Ask::Heal => {
                if f.health_cheat == 0 {
                    return Err("the health cheat is missing");
                }
                ped()?;
                let cheat: extern "system" fn() = std::mem::transmute(f.health_cheat);
                cheat();
                "health and armour".to_owned()
            }
            Ask::Fuel => {
                let v = vehicle()?;
                call(f.set_petrol_level_fraction, &[v[0], v[1], u64::from(1.0f32.to_bits())]);
                "vehicle's tank filled".to_owned()
            }
            Ask::Nitro => {
                let v = vehicle()?;
                call(f.set_nitrous_level, &[v[0], v[1], u64::from(1.0f32.to_bits())]);
                "vehicle's nitro filled".to_owned()
            }
            Ask::Boost => {
                let v = vehicle()?;
                call(f.set_vehicle_forward_speed, &[v[0], v[1], u64::from(BOOST_SPEED.to_bits()), 0]);
                format!("vehicle pushed to {BOOST_SPEED} m/s")
            }
            Ask::VehicleInvincible(on) => {
                let v = vehicle()?;
                call(f.set_entity_invincible, &[v[0], v[1], u64::from(on)]);
                format!("vehicle invincible: {on}")
            }
            Ask::BulletproofTyres(on) => {
                let v = vehicle()?;
                // The native's "can burst": the opposite.
                call(f.set_vehicle_tyres_can_burst, &[v[0], v[1], u64::from(!on)]);
                format!("bulletproof tyres: {on}")
            }
            Ask::Seatbelt(on) => {
                let p = ped()?;
                // The knock-off state: 1 never, 0 the game's own.
                call(f.set_ped_can_be_knocked_off_vehicle, &[p[0], p[1], u64::from(on)]);
                format!("seatbelt: {on}")
            }
            Ask::RefillAmmo => {
                let p = ped()?;
                let done = call(f.refill_ammo_in_current_ped_weapon, &p)[0] & 0xFF != 0;
                format!("current weapon's ammunition refilled: {done}")
            }
            Ask::InfiniteStamina(on) => {
                let p = ped()?;
                let by: f32 = if on { 0.0 } else { 1.0 };
                call(f.set_stamina_depletion_multiplier, &[p[0], p[1], u64::from(by.to_bits())]);
                format!("infinite stamina: {on}")
            }
            Ask::Wanted(level) => {
                let p = ped()?;
                call(f.set_player_wanted_level, &[p[0], p[1], level as u64]);
                if level == 0 {
                    // Cleared, the wanted state too (else the HUD may keep
                    // its stars, as CptnTrainer saw).
                    call(f.clear_player_wanted_level, &p);
                }
                format!("wanted level {level}")
            }
            Ask::NeverWanted(on) => {
                let p = ped()?;
                // The most wanted level 0 (the game's own put back after),
                // the police ignoring the player and wanted levels
                // suppressed: all three held by the game, nothing per frame.
                let max = if on {
                    let was = call(f.get_max_wanted_level, &[])[0] as i32;
                    if MAX_WANTED.load(Ordering::Relaxed) < 0 {
                        MAX_WANTED.store(was.clamp(1, 6), Ordering::Relaxed);
                    }
                    0
                } else {
                    match MAX_WANTED.swap(-1, Ordering::Relaxed) {
                        -1 => 5,
                        was => was,
                    }
                };
                call(f.set_max_wanted_level, &[max as u64]);
                call(f.set_police_ignore_player, &[p[0], p[1], u64::from(on)]);
                call(f.set_wanted_suppressed, &[u64::from(on)]);
                if on {
                    call(f.set_player_wanted_level, &[p[0], p[1], 0]);
                    call(f.clear_player_wanted_level, &p);
                }
                format!("never wanted: {on} (most wanted level {max})")
            }
            Ask::TimeScale(scale) => {
                call(f.set_time_scale, &[u64::from(scale.to_bits())]);
                format!("game speed {scale}")
            }
            Ask::Invincible(on) => {
                let p = ped()?;
                call(f.set_entity_invincible, &[p[0], p[1], u64::from(on)]);
                format!("invincible: {on}")
            }
            Ask::NoRagdoll(on) => {
                let p = ped()?;
                // The native's "can ragdoll": the opposite.
                call(f.set_ped_can_ragdoll, &[p[0], p[1], u64::from(!on)]);
                format!("never falls over: {on}")
            }
            Ask::InfiniteAmmo(on) => {
                let p = ped()?;
                call(f.set_ped_infinite_ammo_clip, &[p[0], p[1], u64::from(on)]);
                format!("infinite ammo: {on}")
            }
        })
    }
}

/// The vehicle a spawn made, the closest to the player: as the player's
/// own, not a cheat's: doors unlocked (for the player too), not stolen,
/// and no wanted level for taking it.
///
/// # Safety
/// As [`call`], with the handlers of `f`.
unsafe fn clean_spawned(f: &Found) -> Result<String, &'static str> {
    if f.get_entity_coords == 0 || f.get_closest_vehicle == 0 {
        return Err("the natives that find it are missing");
    }
    // SAFETY: as this function's contract, each call with its native's
    // arguments.
    unsafe {
        let p = entity(call(f.player_ped_id, &[])).ok_or("no player")?;
        let here = call(f.get_entity_coords, &[p[0], p[1], 1]);
        let near = call(f.get_closest_vehicle, &[here[0], here[1], u64::from(CLEAN_RADIUS.to_bits()), 0, 0]);
        let v = entity(near).ok_or("no vehicle near the player")?;
        call(f.set_vehicle_doors_locked, &[v[0], v[1], 1]);
        call(f.set_vehicle_doors_locked_for_ped, &[v[0], v[1], p[0], p[1], 0]);
        call(f.set_vehicle_is_stolen, &[v[0], v[1], 0]);
        call(f.set_vehicle_influences_wanted_level, &[v[0], v[1], 0]);
    }
    Ok("spawned vehicle unlocked, not stolen, no wanted level".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_hash_as_the_title_does() {
        assert_eq!(joaat("extrasunny"), 0x97AA_0A79);
        assert_eq!(joaat("clear"), 0x36A8_3D84);
        assert_eq!(joaat("RAIN"), joaat("rain"));
    }

    /// Keys the title's spawn takes, from VISE's list of verified ones.
    #[test]
    fn model_keys_are_the_titles() {
        assert_eq!(model_key("banshee"), 0x4892_BE1F_9E76_DE37);
        assert_eq!(model_key("cheetah2"), 0xA7F6_AF9F_0637_077C);
        assert_eq!(model_key("sandking_4dr"), 0x5414_B212_485D_F7C9);
        assert_eq!(model_key("trailergooseneck"), 0x524E_E43F_2896_3650);
        assert_eq!(model_key("Rhino"), 0x833F_7939_ECB6_A4E3);
    }

    #[test]
    fn a_menu_choice_is_queued_as_its_ask() {
        from_menu(World::Clock, Some(4.0));
        from_menu(World::Clock, None);
        from_menu(World::NoRagdoll, Some(1.0));
        from_menu(World::Weather, None);
        let asks: Vec<Ask> = QUEUE.lock().unwrap().drain(..).collect();
        assert_eq!(asks, [Ask::ClockShift(1), Ask::NoRagdoll(true), Ask::Weather(None)]);
    }
}
