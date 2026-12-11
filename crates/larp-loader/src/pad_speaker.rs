//! DualSense built-in speaker routing (`Pad` mix group), ported from the
//! title's PS5 build (and PengVIn's `pengvin-loader/src/pad_speaker.rs`).
//!
//! On the PS5 build, police scanner voices carry effect route 6 and are sent
//! to the mono `Pad` mix group (`PAD_ID = 0x14aa36942`). The Xbox Series build
//! skips creating the `Pad` group, leaves scanner voice settings byte `+0x394`
//! at 0, and rewrites route 6 to fallback route 2 (master/HDMI) because its
//! manager vtable `+0x30` returns 0.
//!
//! This module wraps six direct calls in the 1.0.2.1 title image:
//! - after `PadHaptics` is created (`MAKER_CALL`), create and register the
//!   mono `Pad` mix group and record its index at `PAD_ID`;
//! - when a DualSense audio endpoint is actively playing (`set_output_active`),
//!   mark scanner voices (`SCANNER_VOICE_CALL`, `SCANNER_POSITIONAL_VOICE_CALL`)
//!   with route 6, map route 6 to the `Pad` group (`ROUTE_CALLS`), and append
//!   a mono send into `Pad` inside `VOICE_MIX_CALL`;
//! - when no DualSense audio endpoint is active, downgrade route 6 back to
//!   fallback route 2 so scanner voices stay audible on the main HDMI output.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

const MAKER_CALL: usize = 0x1d2_dd9d;
const PAD_HAPTICS_MAKER: usize = 0x5cb_2fd0;
const ROUTE_LOOKUP: usize = 0x4de_7250;
const ROUTE_CALLS: [usize; 2] = [0x4de_66e9, 0x4de_6ab3];
const VOICE_MIX_CALL: usize = 0x4de_67fd;
const VOICE_MIX: usize = 0x4de_6a20;
const ADD_SEND: usize = 0x4de_7060;
const VOICE_ROUTE_LOAD: usize = 0x4de_6766;
/// `movsx edi, byte ptr [rsi + 0x52e]` at `VOICE_ROUTE_LOAD`.
const VOICE_ROUTE_LOAD_BYTES: [u8; 7] = [0x0f, 0xbe, 0xbe, 0x2e, 0x05, 0x00, 0x00];
const VOICE_ROUTE: usize = 0x52e;
const MAKE_GROUP: usize = 0x180_e380;
const GROUP_INDEX: usize = 0x4ee_f150;
const ADD_GROUP: usize = 0x58f_baa0;
const SCANNER_VOICE_CALL: usize = 0xb9_a41c;
const SCANNER_POSITIONAL_VOICE_CALL: usize = 0xb9_a36c;
const MAKE_VOICE: usize = 0x4a_75b0;
const MANAGER: usize = 0xa92_4088;
const PAD_ID: usize = 0xaa3_6942;
const GROUPS: usize = 0x18;
const GROUP_SIZE: usize = 0x820;
const SPEAKER_ROUTE: i32 = 6;
const FALLBACK_ROUTE: i32 = 2;

type Maker = extern "system" fn();
type MakeGroup = extern "system" fn(usize, *const u8, i32, u8, u8, i32) -> usize;
type GroupIndex = extern "system" fn(usize, usize) -> u32;
type AddGroup = extern "system" fn(usize, usize) -> u64;
type MakeVoice = extern "system" fn(usize, usize, usize, usize) -> usize;
type RouteLookup = extern "system" fn(usize, i32, u8) -> i32;
type VoiceMix = extern "system" fn(usize, usize, usize, usize, usize, i32, f32, f32, f32, usize);
type AddSend = extern "system" fn(i32, f32, *const f32, usize);

static BASE: AtomicUsize = AtomicUsize::new(0);
static INDEX: AtomicU32 = AtomicU32::new(u32::MAX);
static GROUP: AtomicUsize = AtomicUsize::new(0);
static OUTPUT_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Enables or disables routing police scanner voices into the `Pad` mix group.
/// When `false`, route 6 falls back to route 2 (main audio output).
pub fn set_output_active(active: bool) {
    OUTPUT_ACTIVE.store(active, Ordering::Release);
}

/// Returns the `Pad` mix group's address while speaker output is active and
/// the title has created the group.
pub fn group() -> Option<usize> {
    active_index()?;
    match GROUP.load(Ordering::Relaxed) {
        0 => None,
        g => Some(g),
    }
}

fn active_index() -> Option<i32> {
    if !OUTPUT_ACTIVE.load(Ordering::Acquire) {
        return None;
    }
    let index = INDEX.load(Ordering::Acquire);
    (index != u32::MAX).then_some(index as i32)
}

fn voice_route(route: i32, source: i32, output_active: bool) -> i32 {
    match (route, source, output_active) {
        (FALLBACK_ROUTE, SPEAKER_ROUTE, true) => SPEAKER_ROUTE,
        (SPEAKER_ROUTE, _, false) => FALLBACK_ROUTE,
        _ => route,
    }
}

/// The five bytes of a near direct `call target` at `site`.
const fn expected_call(site: usize, target: usize) -> [u8; 5] {
    let rel = (target as isize - (site + 5) as isize) as i32;
    let b = rel.to_le_bytes();
    [0xE8, b[0], b[1], b[2], b[3]]
}

/// # Safety
/// `T` is the function pointer type of the title function at `offset`, and the
/// image is mapped at `BASE`.
unsafe fn at<T: Copy>(offset: usize) -> T {
    const { assert!(size_of::<T>() == size_of::<usize>()) };
    let addr = BASE.load(Ordering::Acquire) + offset;
    // SAFETY: per the caller, `T` is a function pointer, the size of `addr` (asserted above).
    unsafe { std::mem::transmute_copy(&addr) }
}

extern "system" fn scanner_voice(
    engine: usize,
    sound: usize,
    handle: usize,
    settings: usize,
) -> usize {
    if active_index().is_some() && settings != 0 {
        // SAFETY: the verified call passes the title's initialized voice settings;
        // the PS5 build's effect-route field is the byte at +0x394.
        unsafe { std::ptr::write((settings + 0x394) as *mut u8, SPEAKER_ROUTE as u8) };
    }
    // SAFETY: the title's voice maker, whose call `install` redirected here once `BASE` was set.
    let make_voice: MakeVoice = unsafe { at(MAKE_VOICE) };
    make_voice(engine, sound, handle, settings)
}

extern "system" fn scanner_positional_voice(
    engine: usize,
    sound: usize,
    handle: usize,
    settings: usize,
) -> usize {
    if active_index().is_some() && settings != 0 {
        // SAFETY: this call passes the same initialized voice-settings type.
        unsafe { std::ptr::write((settings + 0x394) as *mut u8, SPEAKER_ROUTE as u8) };
    }
    // SAFETY: the title's voice maker, whose call `install` redirected here once `BASE` was set.
    let make_voice: MakeVoice = unsafe { at(MAKE_VOICE) };
    make_voice(engine, sound, handle, settings)
}

extern "system" fn voice_mix(
    engine: usize,
    voice: usize,
    matrix: usize,
    other: usize,
    params: usize,
    route: i32,
    gain: f32,
    haptic_gain: f32,
    factor: f32,
    sends: usize,
) {
    let index = active_index();
    let source = if route == FALLBACK_ROUTE && index.is_some() && voice != 0 {
        // SAFETY: the verified caller read the same byte from this voice before calling.
        i32::from(unsafe { std::ptr::read_volatile((voice + VOICE_ROUTE) as *const i8) })
    } else {
        route
    };
    let route = voice_route(route, source, index.is_some());
    // SAFETY: the title's voice mix, whose call `install` redirected here once `BASE` was set.
    let voice_mix: VoiceMix = unsafe { at(VOICE_MIX) };
    voice_mix(
        engine,
        voice,
        matrix,
        other,
        params,
        route,
        gain,
        haptic_gain,
        factor,
        sends,
    );
    let Some(index) = index else { return };
    if route != SPEAKER_ROUTE || sends == 0 {
        return;
    }
    // The title's send builder uses two fixed arrays of 15 entries, with
    // counts at +4 and +0x54. Only append when both have room.
    // SAFETY: `sends` is the non-null send builder the title just gave its own
    // voice mix, on its thread; `ADD_SEND` is the title's function that appends
    // to it, called only while both arrays have room.
    unsafe {
        let count = std::ptr::read_unaligned((sends + 4) as *const u32);
        let matrices = std::ptr::read_unaligned((sends + 0x54) as *const u32);
        if count >= 15 || matrices >= 15 {
            return;
        }
        let mut mono = [0.0f32; 16];
        mono[0] = 2.0;
        at::<AddSend>(ADD_SEND)(index, gain, mono.as_ptr(), sends);
    }
}

extern "system" fn makers() {
    // SAFETY: the title's `PadHaptics` maker, whose call `install` redirected here once `BASE`
    // was set.
    let maker: Maker = unsafe { at(PAD_HAPTICS_MAKER) };
    maker();
    let base = BASE.load(Ordering::Acquire);
    // SAFETY: runs at title startup on the audio init thread, right after it
    // made `PadHaptics` with the same calls; `MANAGER` is its global pointer.
    unsafe {
        let manager = *((base + MANAGER) as *const usize);
        if manager == 0 {
            tracing::warn!("DualSense speaker: no mix group manager; the Pad group is not made");
            return;
        }
        let group = at::<MakeGroup>(MAKE_GROUP)(manager, c"Pad".as_ptr().cast(), 1, 1, 0, -1);
        if group == 0 {
            tracing::warn!("DualSense speaker: the title made no Pad group");
            return;
        }
        let pool = *((manager + GROUPS) as *const usize);
        let index = at::<GroupIndex>(GROUP_INDEX)(pool, group) & 0xffff;
        if group != pool + index as usize * GROUP_SIZE {
            tracing::warn!(
                group = format_args!("{group:#x}"),
                index,
                "DualSense speaker: the Pad group is not where its index says; not used"
            );
            return;
        }
        *((base + PAD_ID) as *mut u16) = index as u16;
        at::<AddGroup>(ADD_GROUP)(manager, group);
        GROUP.store(group, Ordering::Relaxed);
        INDEX.store(index, Ordering::Release);
        tracing::info!(
            index,
            group = format_args!("{group:#x}"),
            "DualSense speaker: the Pad group is made"
        );
    }
}

extern "system" fn route(engine: usize, route: i32, flag: u8) -> i32 {
    let index = active_index();
    let routed = voice_route(route, route, index.is_some());
    match index {
        Some(index) if route == SPEAKER_ROUTE => index,
        _ => {
            // SAFETY: the title's route lookup, whose call `install` redirected here once `BASE`
            // was set.
            let lookup: RouteLookup = unsafe { at(ROUTE_LOOKUP) };
            lookup(engine, routed, flag)
        }
    }
}

/// Installs the six call-site hooks that create the mono `Pad` mix group and
/// route police scanner voices to it while a DualSense audio endpoint is active.
///
/// Validates every call site and the voice-route load instruction before
/// modifying any code, so another title build is left untouched.
///
/// # Safety
/// The image of `size` bytes at `base` stays mapped and nothing of it runs yet.
#[cfg(windows)]
pub unsafe fn install(base: usize, size: usize) -> bool {
    // Keep `MAKER_CALL` last so if a later OS error aborts midway, `INDEX`
    // stays unset and every earlier hook delegates transparently to the title.
    let calls = [
        (ROUTE_CALLS[0], ROUTE_LOOKUP, route as *const () as usize),
        (ROUTE_CALLS[1], ROUTE_LOOKUP, route as *const () as usize),
        (VOICE_MIX_CALL, VOICE_MIX, voice_mix as *const () as usize),
        (
            SCANNER_VOICE_CALL,
            MAKE_VOICE,
            scanner_voice as *const () as usize,
        ),
        (
            SCANNER_POSITIONAL_VOICE_CALL,
            MAKE_VOICE,
            scanner_positional_voice as *const () as usize,
        ),
        (MAKER_CALL, PAD_HAPTICS_MAKER, makers as *const () as usize),
    ];

    if VOICE_ROUTE_LOAD + VOICE_ROUTE_LOAD_BYTES.len() > size {
        return false;
    }
    // SAFETY: bounds checked above against the idle mapped image.
    let route_load = unsafe {
        std::slice::from_raw_parts(
            (base + VOICE_ROUTE_LOAD) as *const u8,
            VOICE_ROUTE_LOAD_BYTES.len(),
        )
    };
    if route_load != VOICE_ROUTE_LOAD_BYTES {
        tracing::warn!(
            "DualSense speaker: not installed, unexpected title voice route load (another build?)"
        );
        return false;
    }

    for &(site, target, _) in &calls {
        if site + 5 > size {
            return false;
        }
        let expected = expected_call(site, target);
        // SAFETY: bounds checked above against the idle mapped image.
        let found = unsafe { std::slice::from_raw_parts((base + site) as *const u8, 5) };
        if found != expected {
            tracing::warn!(
                site = format_args!("{site:#x}"),
                "DualSense speaker: not installed, unexpected call site (another build?)"
            );
            return false;
        }
    }

    BASE.store(base, Ordering::Release);
    for &(site, target, hook) in &calls {
        let expected = expected_call(site, target);
        // SAFETY: verified call site inside the idle mapped image, `hook`
        // matches the callee signature and lives for the process.
        if let Err(error) = unsafe { crate::detour::call_site(base + site, &expected, hook) } {
            tracing::warn!(
                site = format_args!("{site:#x}"),
                %error,
                "DualSense speaker: title hook failed"
            );
            return false;
        }
    }

    tracing::info!(
        "DualSense speaker: route 6 goes to the Pad group while a DualSense audio endpoint is playing"
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_route_switches_between_pad_and_fallback() {
        // Active speaker restores downgraded route 2 -> 6 when voice carries route 6.
        assert_eq!(
            voice_route(FALLBACK_ROUTE, SPEAKER_ROUTE, true),
            SPEAKER_ROUTE
        );
        // Active speaker preserves genuine route 2 voices.
        assert_eq!(
            voice_route(FALLBACK_ROUTE, FALLBACK_ROUTE, true),
            FALLBACK_ROUTE
        );
        // Inactive speaker downgrades route 6 -> 2 so audio falls back to HDMI.
        assert_eq!(
            voice_route(SPEAKER_ROUTE, SPEAKER_ROUTE, false),
            FALLBACK_ROUTE
        );
        assert_eq!(
            voice_route(SPEAKER_ROUTE, FALLBACK_ROUTE, false),
            FALLBACK_ROUTE
        );
        // Other routes stay untouched in both states.
        assert_eq!(voice_route(7, 7, true), 7);
        assert_eq!(voice_route(7, 7, false), 7);
        assert_eq!(voice_route(0, 0, true), 0);
    }

    #[test]
    fn expected_calls_match_verified_1021_instructions() {
        let cases = [
            (
                MAKER_CALL,
                PAD_HAPTICS_MAKER,
                [0xe8, 0x2e, 0x52, 0xf8, 0x03],
            ),
            (ROUTE_CALLS[0], ROUTE_LOOKUP, [0xe8, 0x62, 0x0b, 0x00, 0x00]),
            (ROUTE_CALLS[1], ROUTE_LOOKUP, [0xe8, 0x98, 0x07, 0x00, 0x00]),
            (VOICE_MIX_CALL, VOICE_MIX, [0xe8, 0x1e, 0x02, 0x00, 0x00]),
            (
                SCANNER_VOICE_CALL,
                MAKE_VOICE,
                [0xe8, 0x8f, 0xd1, 0x90, 0xff],
            ),
            (
                SCANNER_POSITIONAL_VOICE_CALL,
                MAKE_VOICE,
                [0xe8, 0x3f, 0xd2, 0x90, 0xff],
            ),
        ];
        for (site, target, want) in cases {
            let got = expected_call(site, target);
            assert_eq!(got, want, "call mismatch at {site:#x}");
            let rel = i32::from_le_bytes(got[1..5].try_into().unwrap());
            assert_eq!((site + 5).wrapping_add_signed(rel as isize), target);
        }
    }
}
