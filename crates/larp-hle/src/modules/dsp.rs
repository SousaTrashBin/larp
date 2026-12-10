//! The console's audio DSP (`chad.dll`): streams that convolve blocks of
//! float samples with an impulse response (reverb), or run other block
//! transforms, on a coprocessor.
//!
//! A title connects once with a memory block for the DSP, activates
//! streams, and submits one command per block (gains, an input and an
//! output buffer). Activation hands back a status block whose second word is
//! the ticket of the last completed command and whose fourth is its result;
//! the title checks it one block later and treats a late command as an
//! overrun. Commands complete when submitted here, or, with
//! `LARP_DSP_ASYNC=1` (or `LARP_AUDIO_OFFLOAD=1`), convolution commands run on
//! DSP threads and complete there, as on the coprocessor (`LARP_DSP_THREADS`,
//! default 2, 1..=8). `LARP_DSP_GAIN` (0..=4, default 1) scales every block's
//! gains. From Androtim/MiniXS (ReTerryDavis/ReVIctory #37, GPL-3.0-or-later).
//!
//! Mono 1024-sample convolution streams are computed on the CPU using
//! partitioned frequency-domain convolution ([`convolution`]) with a 1024-point
//! real-to-complex and complex-to-real FFT ([`fft`]). Unsupported stream kinds,
//! channel counts, or block sizes output silence.
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Mutex, OnceLock};
use std::thread::JoinHandle;

mod convolution;
mod fft;

use convolution::ConvolutionState;

use super::xasync::E_INVALIDARG;
use super::xgameruntime::{HRESULT, S_OK};
use crate::{HleModule, hle_export};

const E_POINTER: HRESULT = 0x8000_4003_u32 as i32;
const E_FAIL: HRESULT = 0x8000_4005_u32 as i32;
const E_OUTOFMEMORY: HRESULT = 0x8007_000E_u32 as i32;

const CONVOLUTION: u32 = 1;
/// Option bits that need a stereo stream, and one convolution refuses.
const STEREO_OPTIONS: u32 = 2 | 8;
const NOT_FOR_CONVOLUTION: u32 = 4;

const BLOCK_SIZE: usize = 1024;
/// Blocks a DSP thread's queue holds before the title waits to submit more.
const WORKER_QUEUE_CAPACITY: usize = 256;
/// Input copies kept per stream for reuse.
const MAX_SPARE_BUFFERS: usize = 4;

static NEXT_STREAM_ID: AtomicU32 = AtomicU32::new(0);
/// Blocks submitted while the stream's previous one was still running.
static LATE: AtomicU64 = AtomicU64::new(0);

/// `LARP_AUDIO_OFFLOAD` / `LARP_DSP_ASYNC`: either `1` turns the DSP threads
/// on, a `0` in either keeps them off.
fn async_enabled_from(global: Option<&str>, module: Option<&str>) -> bool {
    let on = |v: Option<&str>| v.is_some_and(|v| v.trim() == "1");
    let off = |v: Option<&str>| v.is_some_and(|v| v.trim() == "0");
    (on(global) || on(module)) && !off(global) && !off(module)
}

/// `LARP_DSP_GAIN` (0..=4, default 1).
fn gain_from(value: Option<&str>) -> f32 {
    value
        .and_then(|v| v.trim().parse::<f32>().ok())
        .filter(|g| g.is_finite())
        .map_or(1.0, |g| g.clamp(0.0, 4.0))
}

fn dsp_gain() -> f32 {
    static GAIN: OnceLock<f32> = OnceLock::new();
    *GAIN.get_or_init(|| {
        let gain = gain_from(std::env::var("LARP_DSP_GAIN").ok().as_deref());
        if gain != 1.0 {
            tracing::info!(gain, "audio DSP: block gains scaled (LARP_DSP_GAIN)");
        }
        gain
    })
}

/// Whether convolution commands run on the DSP threads (never in unit tests).
fn asynchronous() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let global = std::env::var("LARP_AUDIO_OFFLOAD").ok();
        let module = std::env::var("LARP_DSP_ASYNC").ok();
        let on = !cfg!(test) && async_enabled_from(global.as_deref(), module.as_deref());
        if on {
            tracing::info!(threads = threads(), "audio DSP: convolution on DSP threads (LARP_DSP_ASYNC)");
        }
        on
    })
}

/// `LARP_DSP_THREADS` (default 2, 1..=8).
fn threads() -> usize {
    std::env::var("LARP_DSP_THREADS")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .map_or(2, |n| n.clamp(1, 8))
}

/// DSP threads run above the title's ordinary ones, as its mixer waits on them.
fn raise_priority() {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
    // SAFETY: the current thread's pseudo-handle.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
}

/// Whether the CPU convolution reverb is enabled. Read once so the audio
/// command path does not query the process environment for every block.
fn reverb_enabled_value(value: Option<&str>) -> bool {
    !value.is_some_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "0" | "off" | "false" | "no"
        )
    })
}

fn reverb_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        let enabled = reverb_enabled_value(std::env::var("LARP_DSP_REVERB").ok().as_deref());
        if !enabled {
            tracing::info!("audio DSP: CPU convolution reverb disabled; passing dry input through");
        }
        enabled
    })
}

/// Dry bypass for a convolution stream, preserving the DSP command's gain ramp.
fn dry_passthrough(input: &[f32], output: &mut [f32], gains: [f32; 2]) {
    let gain_step = (gains[1] - gains[0]) / (BLOCK_SIZE as f32);
    for i in 0..BLOCK_SIZE {
        output[i] = input[i] * (gains[0] + gain_step * i as f32);
    }
}

pub struct Dsp {
    max_streams: u32,
    active: Mutex<u32>,
}

/// What activation describes.
#[repr(C, packed)]
pub struct StreamDesc {
    kind: u32,
    options: u32,
    frames: u32,
    channels: u32,
    ir_floats: u32,
    ir: *const f32,
}

/// The status block a stream's owner polls.
#[repr(C)]
pub struct Status {
    submitted: AtomicU32,
    completed: AtomicU32,
    reserved: u32,
    result: AtomicI32,
}

/// Whether the byte ranges `[a_start, a_end)` and `[b_start, b_end)` overlap.
fn ranges_overlap(a_start: usize, a_end: usize, b_start: usize, b_end: usize) -> bool {
    a_start < b_end && b_start < a_end
}

pub struct Stream {
    dsp: *mut Dsp,
    id: u32,
    frames: u32,
    channels: u32,
    /// Read by the title's threads; `completed` and `result` written by
    /// whichever thread runs the block.
    status: Box<Status>,
    has_convolution: bool,
    /// Blocks run on the DSP threads ([`asynchronous`]; convolution streams).
    asynchronous: bool,
    /// Blocks on the DSP threads not done yet.
    in_flight: AtomicU32,
    /// The output byte ranges of blocks on the DSP threads, `(ticket, start,
    /// end)`: a block whose input is one of them waits for it.
    active_outputs: Mutex<Vec<(u32, usize, usize)>>,
    /// A stream's blocks run on one thread in order, so this is not contended.
    convolution: Mutex<Option<ConvolutionState>>,
    /// Input copies for reuse.
    spare: Mutex<Vec<Vec<f32>>>,
}

/// One block of work.
#[repr(C)]
pub struct Command {
    gains: [f32; 2],
    input: *const f32,
    output: *mut f32,
    reserved: u64,
}

struct Job {
    stream: *const Stream,
    /// The input block, copied (`None` gives silence).
    input: Option<Vec<f32>>,
    gains: [f32; 2],
    output: *mut f32,
    ticket: u32,
}

// SAFETY: `XDspDeactivate` frees the stream only once its `in_flight` is 0;
// the title leaves the output alone until `status.completed` reaches `ticket`.
unsafe impl Send for Job {}

/// The DSP threads: a stream's blocks go to thread `id % count`.
struct WorkerPool {
    senders: Vec<Mutex<Option<SyncSender<Job>>>>,
    #[allow(dead_code)]
    handles: Mutex<Vec<JoinHandle<()>>>,
}

impl WorkerPool {
    fn new(count: usize, queue_capacity: usize) -> Self {
        let count = count.max(1);
        let mut senders = Vec::with_capacity(count);
        let mut handles = Vec::with_capacity(count);
        for i in 0..count {
            let (tx, rx) = sync_channel::<Job>(queue_capacity.max(1));
            match std::thread::Builder::new().name(format!("larp-dsp-{i}")).spawn(move || {
                raise_priority();
                while let Ok(job) = rx.recv() {
                    run_job(job);
                }
            }) {
                Ok(handle) => {
                    senders.push(Mutex::new(Some(tx)));
                    handles.push(handle);
                }
                Err(e) => {
                    tracing::warn!(error = %e, worker = i, "audio DSP: DSP thread not started");
                    senders.push(Mutex::new(None));
                }
            }
        }
        Self { senders, handles: Mutex::new(handles) }
    }

    /// Queues `job` on its stream's thread; the job back if that thread is gone.
    fn submit(&self, stream_id: usize, job: Job) -> Result<(), Job> {
        let tx = self.senders[stream_id % self.senders.len()].lock().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(tx) = tx else {
            return Err(job);
        };
        tx.send(job).map_err(|e| e.0)
    }
}

/// The process's DSP threads, made on first use and never joined (a join at
/// exit could wait under the loader lock).
fn workers() -> &'static WorkerPool {
    static WORKERS: OnceLock<WorkerPool> = OnceLock::new();
    WORKERS.get_or_init(|| WorkerPool::new(threads(), WORKER_QUEUE_CAPACITY))
}

pub extern "system" fn XDspConnectWithMaximumStreamLimit(
    base: *mut c_void,
    base_length: u32,
    ir_seconds: u32,
    max_streams: u32,
    max_channels: u32,
    out: *mut *mut Dsp,
) -> HRESULT {
    if base.is_null()
        || !(0x1_0000..=0x1F40_0000).contains(&base_length)
        || ir_seconds > 0x80
        || max_streams > 0x100
        || max_channels > 2
    {
        return E_INVALIDARG;
    }
    if out.is_null() {
        return E_POINTER;
    }
    tracing::debug!(
        base_length,
        ir_seconds,
        max_streams,
        max_channels,
        "audio DSP: connected"
    );
    let dsp = Box::new(Dsp {
        max_streams,
        active: Mutex::new(0),
    });
    // SAFETY: checked non-null.
    unsafe { out.write(Box::into_raw(dsp)) };
    S_OK
}

pub extern "system" fn XDspDisconnect(dsp: *mut Dsp) -> HRESULT {
    if dsp.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: made by `XDspConnectWithMaximumStreamLimit`; disconnected
    // once, after its streams.
    drop(unsafe { Box::from_raw(dsp) });
    S_OK
}

fn valid(desc: &StreamDesc) -> bool {
    let (kind, options, frames, channels) = (desc.kind, desc.options, desc.frames, desc.channels);
    let shape = if kind == CONVOLUTION {
        (1..=2).contains(&channels)
            && matches!(frames, 0x200 | 0x400)
            && options & NOT_FOR_CONVOLUTION == 0
    } else {
        channels == 1 && matches!(frames, 0x200 | 0x400 | 0x800)
    };
    shape && (options & STEREO_OPTIONS == 0 || channels == 2)
}

pub extern "system" fn XDspActivate(
    dsp: *mut Dsp,
    desc: *const StreamDesc,
    status: *mut *const Status,
    stream: *mut *mut Stream,
) -> HRESULT {
    if status.is_null() || stream.is_null() {
        return E_POINTER;
    }
    if dsp.is_null() || desc.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null; the title passes its description.
    let desc = unsafe { &*desc };
    if !valid(desc) {
        return E_INVALIDARG;
    }
    let (kind, options, frames, channels) = (desc.kind, desc.options, desc.frames, desc.channels);
    tracing::trace!(
        kind,
        options,
        frames,
        channels,
        "audio DSP stream: activated"
    );
    {
        // SAFETY: a connection from `XDspConnectWithMaximumStreamLimit`.
        let dsp = unsafe { &*dsp };
        let mut active = dsp.active.lock().unwrap_or_else(|e| e.into_inner());
        if *active >= dsp.max_streams {
            return E_OUTOFMEMORY;
        }
        *active += 1;
    }
    let convolution = ConvolutionState::from_desc(desc);
    let has_convolution = convolution.is_some();
    let new = Box::new(Stream {
        dsp,
        id: NEXT_STREAM_ID.fetch_add(1, Ordering::Relaxed),
        frames: desc.frames,
        channels: desc.channels,
        status: Box::new(Status {
            submitted: AtomicU32::new(0),
            completed: AtomicU32::new(0),
            reserved: 0,
            result: AtomicI32::new(S_OK),
        }),
        has_convolution,
        asynchronous: has_convolution && asynchronous(),
        in_flight: AtomicU32::new(0),
        active_outputs: Mutex::new(Vec::new()),
        convolution: Mutex::new(convolution),
        spare: Mutex::new(Vec::new()),
    });
    // SAFETY: checked non-null.
    unsafe {
        status.write(std::ptr::from_ref(new.status.as_ref()));
        stream.write(Box::into_raw(new));
    }
    S_OK
}

pub extern "system" fn XDspDeactivate(stream: *mut Stream) -> HRESULT {
    if stream.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: made by `XDspActivate`; blocks still on the DSP threads use it.
    let in_flight = unsafe { &(*stream).in_flight };
    let started = std::time::Instant::now();
    let mut spins = 0u32;
    while in_flight.load(Ordering::Acquire) != 0 {
        if started.elapsed() > std::time::Duration::from_secs(5) {
            tracing::warn!("audio DSP: blocks still running at deactivation; the stream is kept");
            return S_OK;
        }
        spins = spins.saturating_add(1);
        if spins <= 64 {
            std::thread::yield_now();
        } else {
            std::thread::sleep(std::time::Duration::from_micros(200));
        }
    }
    // SAFETY: made by `XDspActivate`; deactivated once, nothing in flight.
    let stream = unsafe { Box::from_raw(stream) };
    if stream.asynchronous {
        tracing::debug!(stream = stream.id, late_blocks_all_streams = LATE.load(Ordering::Relaxed), "audio DSP stream deactivated");
    }
    // SAFETY: the connection outlives its streams.
    let dsp = unsafe { &*stream.dsp };
    *dsp.active.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
    S_OK
}

/// Processes one block and publishes completion: mono 1024-sample convolution
/// runs on the CPU (on the DSP threads when they are on); unsupported modes
/// write silence.
pub extern "system" fn XDspSubmitCommand(
    stream: *mut Stream,
    command: *const Command,
    ticket: *mut u32,
) -> HRESULT {
    if stream.is_null() || command.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: a stream from `XDspActivate`, the title's command. Shared, as a
    // DSP thread may still be finishing the stream's previous block.
    let (s, command) = unsafe { (&*stream, &*command) };
    let next = s.status.submitted.load(Ordering::Relaxed).wrapping_add(1);
    let samples = (s.frames * s.channels) as usize;
    let byte_len = samples * size_of::<f32>();
    let input = if s.has_convolution && !command.output.is_null() && !command.input.is_null() {
        // A block whose input is a running block's output waits for it.
        if s.asynchronous && s.in_flight.load(Ordering::Acquire) != 0 {
            let in_start = command.input as usize;
            let in_end = in_start.saturating_add(byte_len);
            let mut spins = 0u32;
            while s
                .active_outputs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .any(|&(_, start, end)| ranges_overlap(in_start, in_end, start, end))
            {
                spins = spins.saturating_add(1);
                if spins <= 64 {
                    std::thread::yield_now();
                } else {
                    std::thread::sleep(std::time::Duration::from_micros(50));
                }
            }
        }
        // SAFETY: the title's input holds one block, and no running block
        // writes it; copied, as the title may reuse it once this returns.
        let raw = unsafe { std::slice::from_raw_parts(command.input, samples) };
        let mut block = s.spare.lock().unwrap_or_else(|e| e.into_inner()).pop().unwrap_or_default();
        block.clear();
        block.extend_from_slice(raw);
        Some(block)
    } else {
        None
    };
    let scale = dsp_gain();
    let job = Job { stream: s, input, gains: command.gains.map(|g| g * scale), output: command.output, ticket: next };
    s.status.submitted.store(next, Ordering::Release);
    if !ticket.is_null() {
        // SAFETY: optional out parameter.
        unsafe { ticket.write(next) };
    }
    if s.asynchronous {
        if !command.output.is_null() {
            let start = command.output as usize;
            s.active_outputs.lock().unwrap_or_else(|e| e.into_inner()).push((next, start, start.saturating_add(byte_len)));
        }
        if s.in_flight.fetch_add(1, Ordering::AcqRel) != 0 && LATE.fetch_add(1, Ordering::Relaxed) < 5 {
            tracing::warn!(ticket = next, "audio DSP: a block submitted while the previous one still runs");
        }
        if let Err(job) = workers().submit(s.id as usize, job) {
            run_job(job);
        }
    } else {
        run_job(job);
    }
    S_OK
}

/// Runs one block (a panic in it gives silence and `E_FAIL`) and publishes
/// its completion.
fn run_job(job: Job) {
    let Job { stream, input, gains, output, ticket } = job;
    // SAFETY: `XDspDeactivate` frees the stream only once `in_flight` is 0.
    let s = unsafe { &*stream };
    let samples = (s.frames * s.channels) as usize;
    let silence = || {
        if !output.is_null() {
            // SAFETY: the title's output buffer holds one block of the stream.
            unsafe { std::ptr::write_bytes(output, 0, samples) };
        }
    };
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match input.as_deref() {
        Some(input) if !output.is_null() => {
            // SAFETY: the title's output buffer holds one block of the stream.
            let out = unsafe { std::slice::from_raw_parts_mut(output, samples) };
            match s.convolution.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                Some(conv) if reverb_enabled() => conv.process(input, out, gains),
                Some(_) => dry_passthrough(input, out, gains),
                None => out.fill(0.0),
            }
        }
        _ => silence(),
    }));
    let result = if ran.is_err() {
        tracing::error!(stream = s.id, ticket, "audio DSP: a block panicked");
        silence();
        E_FAIL
    } else {
        S_OK
    };
    if s.asynchronous && !output.is_null() {
        s.active_outputs.lock().unwrap_or_else(|e| e.into_inner()).retain(|&(t, _, _)| t != ticket);
    }
    if let Some(block) = input {
        let mut spare = s.spare.lock().unwrap_or_else(|e| e.into_inner());
        if spare.len() < MAX_SPARE_BUFFERS {
            spare.push(block);
        }
    }
    s.status.result.store(result, Ordering::Relaxed);
    // Release: the output is visible before `completed`.
    s.status.completed.store(ticket, Ordering::Release);
    if s.asynchronous {
        s.in_flight.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "dsp",
        dlls: &["chad.dll"],
        exports: vec![
            hle_export!(XDspConnectWithMaximumStreamLimit),
            hle_export!(XDspDisconnect),
            hle_export!(XDspActivate),
            hle_export!(XDspDeactivate),
            hle_export!(XDspSubmitCommand),
        ],
    }
}

#[cfg(test)]
pub(super) fn test_desc(kind: u32, frames: u32, channels: u32, ir: &[f32]) -> StreamDesc {
    StreamDesc {
        kind,
        options: 0,
        frames,
        channels,
        ir_floats: ir.len() as u32,
        ir: if ir.is_empty() {
            std::ptr::null()
        } else {
            ir.as_ptr()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::fft::{FFT_SIZE, IFFT_SCALE};
    use super::*;

    #[test]
    fn reverb_switch_defaults_on_and_accepts_off_values() {
        assert!(reverb_enabled_value(None));
        assert!(reverb_enabled_value(Some("1")));
        assert!(reverb_enabled_value(Some("true")));
        assert!(!reverb_enabled_value(Some("0")));
        assert!(!reverb_enabled_value(Some("off")));
        assert!(!reverb_enabled_value(Some(" false ")));
    }

    #[test]
    fn dry_bypass_preserves_input_and_gain_ramp() {
        let input = vec![1.0f32; BLOCK_SIZE];
        let mut output = vec![0.0f32; BLOCK_SIZE];
        dry_passthrough(&input, &mut output, [0.25, 0.75]);
        assert!((output[0] - 0.25).abs() < 1e-6);
        assert!((output[BLOCK_SIZE - 1] - (0.25 + 0.5 * 1023.0 / 1024.0)).abs() < 1e-6);
    }

    #[test]
    fn unsupported_modes_output_silence_and_publish_completion() {
        let mut dsp_mem = vec![0u8; 0x1_0000];
        let mut dsp = std::ptr::null_mut();
        let hr = XDspConnectWithMaximumStreamLimit(
            dsp_mem.as_mut_ptr().cast(),
            dsp_mem.len() as u32,
            1,
            4,
            2,
            &mut dsp,
        );
        assert_eq!(hr, S_OK);
        assert!(!dsp.is_null());

        let dummy_ir = vec![1.0f32; FFT_SIZE];
        for (kind, frames, channels, ir) in [
            (CONVOLUTION, BLOCK_SIZE as u32, 2, &[][..]),
            (CONVOLUTION, 0x200, 1, dummy_ir.as_slice()),
            (2, BLOCK_SIZE as u32, 1, &[][..]),
        ] {
            let desc = test_desc(kind, frames, channels, ir);
            let mut status_ptr = std::ptr::null();
            let mut stream = std::ptr::null_mut();
            assert_eq!(XDspActivate(dsp, &desc, &mut status_ptr, &mut stream), S_OK);
            assert!(!status_ptr.is_null());
            assert!(!stream.is_null());

            let samples = (frames * channels) as usize;
            let input = vec![1.0f32; samples];
            let mut output = vec![1.0f32; samples + 16];
            let cmd = Command {
                gains: [1.0, 1.0],
                input: input.as_ptr(),
                output: output.as_mut_ptr(),
                reserved: 0,
            };
            let mut ticket = 0u32;
            assert_eq!(XDspSubmitCommand(stream, &cmd, &mut ticket), S_OK);
            assert_eq!(ticket, 1);
            assert!(output[..samples].iter().all(|&s| s == 0.0));
            assert!(output[samples..].iter().all(|&s| s == 1.0));

            // SAFETY: `status_ptr` points to the stream's live status block until deactivation.
            let status = unsafe { &*status_ptr };
            assert_eq!(status.submitted.load(Ordering::Acquire), 1);
            assert_eq!(status.completed.load(Ordering::Acquire), 1);
            assert_eq!(status.result.load(Ordering::Acquire), S_OK);

            assert_eq!(XDspDeactivate(stream), S_OK);
        }

        assert_eq!(XDspDisconnect(dsp), S_OK);
    }

    #[test]
    fn active_mono_convolution_runs_through_submit_command() {
        let mut dsp_mem = vec![0u8; 0x1_0000];
        let mut dsp = std::ptr::null_mut();
        assert_eq!(
            XDspConnectWithMaximumStreamLimit(
                dsp_mem.as_mut_ptr().cast(),
                dsp_mem.len() as u32,
                1,
                4,
                2,
                &mut dsp,
            ),
            S_OK
        );

        let mut ir = vec![0.0f32; FFT_SIZE];
        ir[2 * 4] = 1.0;
        let desc = test_desc(CONVOLUTION, BLOCK_SIZE as u32, 1, &ir);
        let mut status_ptr = std::ptr::null();
        let mut stream = std::ptr::null_mut();
        assert_eq!(XDspActivate(dsp, &desc, &mut status_ptr, &mut stream), S_OK);

        let mut input = vec![0.0f32; BLOCK_SIZE];
        input[0] = 1.0;
        let mut output = vec![0.0f32; BLOCK_SIZE];
        let cmd = Command {
            gains: [0.25, 0.75],
            input: input.as_ptr(),
            output: output.as_mut_ptr(),
            reserved: 0,
        };
        let mut ticket = 0u32;
        assert_eq!(XDspSubmitCommand(stream, &cmd, &mut ticket), S_OK);
        assert_eq!(ticket, 1);

        // SAFETY: `status_ptr` points to the stream's live status block until deactivation.
        let status = unsafe { &*status_ptr };
        assert_eq!(
            (status.submitted.load(Ordering::Acquire), status.completed.load(Ordering::Acquire), status.result.load(Ordering::Acquire)),
            (1, 1, S_OK)
        );

        for (i, &sample) in output.iter().enumerate() {
            let n = (BLOCK_SIZE + i) as f32;
            let gain = 0.25 + 0.5 * (i as f32 / BLOCK_SIZE as f32);
            let expected = 2.0
                * (2.0 * std::f32::consts::PI * 4.0 * n / FFT_SIZE as f32).cos()
                * IFFT_SCALE
                * gain;
            assert!(
                (sample - expected).abs() < 1e-5,
                "sample {i}: {sample} vs {expected}"
            );
        }

        assert_eq!(XDspDeactivate(stream), S_OK);
        assert_eq!(XDspDisconnect(dsp), S_OK);
    }

    #[test]
    fn async_and_gain_switches() {
        assert!(!async_enabled_from(None, None));
        assert!(async_enabled_from(Some("1"), None));
        assert!(async_enabled_from(None, Some("1")));
        assert!(!async_enabled_from(Some("1"), Some("0")));
        assert_eq!(gain_from(None), 1.0);
        assert_eq!(gain_from(Some(" 0.5 ")), 0.5);
        assert_eq!(gain_from(Some("9")), 4.0);
        assert_eq!(gain_from(Some("-1")), 0.0);
        assert_eq!(gain_from(Some("nan")), 1.0);
        assert_eq!(gain_from(Some("loud")), 1.0);
    }

    /// Blocks run on the DSP threads give the samples the synchronous path
    /// gives, in place too, and publish each ticket once it is written.
    #[test]
    fn dsp_threads_match_the_synchronous_path() {
        let mut dsp_mem = vec![0u8; 0x1_0000];
        let mut dsp = std::ptr::null_mut();
        assert_eq!(XDspConnectWithMaximumStreamLimit(dsp_mem.as_mut_ptr().cast(), dsp_mem.len() as u32, 1, 4, 2, &mut dsp), S_OK);
        let ir: Vec<f32> = (0..3 * FFT_SIZE).map(|i| ((i * 37 % 101) as f32 - 50.0) / 500.0).collect();
        let blocks: Vec<Vec<f32>> = (0..12).map(|b| (0..BLOCK_SIZE).map(|i| (((b * 1031 + i * 7) % 97) as f32 - 48.0) / 64.0).collect()).collect();
        let mut outputs = Vec::new();
        for threaded in [false, true] {
            let desc = test_desc(CONVOLUTION, BLOCK_SIZE as u32, 1, &ir);
            let mut status_ptr = std::ptr::null();
            let mut stream = std::ptr::null_mut();
            assert_eq!(XDspActivate(dsp, &desc, &mut status_ptr, &mut stream), S_OK);
            // SAFETY: just activated, nothing submitted.
            unsafe { (*stream).asynchronous = threaded };
            // SAFETY: the stream's live status block.
            let status = unsafe { &*status_ptr };
            let mut got = Vec::new();
            for (b, block) in blocks.iter().enumerate() {
                // Every other block in place.
                let mut buffer = block.clone();
                let mut separate = vec![0.0f32; BLOCK_SIZE];
                let in_place = b % 2 == 0;
                let output = if in_place { buffer.as_mut_ptr() } else { separate.as_mut_ptr() };
                let cmd = Command { gains: [0.5, 1.0], input: buffer.as_ptr(), output, reserved: 0 };
                let mut ticket = 0;
                assert_eq!(XDspSubmitCommand(stream, &cmd, &mut ticket), S_OK);
                assert_eq!(ticket, b as u32 + 1);
                let started = std::time::Instant::now();
                while status.completed.load(Ordering::Acquire) != ticket {
                    assert!(started.elapsed().as_secs() < 10, "block {b} never completed");
                    std::thread::yield_now();
                }
                assert_eq!(status.result.load(Ordering::Acquire), S_OK);
                got.push(if in_place { buffer } else { separate });
            }
            assert_eq!(XDspDeactivate(stream), S_OK);
            outputs.push(got);
        }
        assert!(outputs[0].iter().flatten().any(|&s| s != 0.0));
        assert_eq!(outputs[0], outputs[1]);
        assert_eq!(XDspDisconnect(dsp), S_OK);
    }
}

/// Sizes and offsets matching GDK `xdspaudio.h`.
#[cfg(test)]
mod abi {
    use super::*;

    #[test]
    fn layouts_match_the_console() {
        assert_layout!(StreamDesc, 28, {
            kind: 0,
            options: 4,
            frames: 8,
            channels: 12,
            ir_floats: 16,
            ir: 20,
        });
        assert_layout!(Status, 16, {
            submitted: 0,
            completed: 4,
            reserved: 8,
            result: 12,
        });
        assert_layout!(Command, 32, {
            gains: 0,
            input: 8,
            output: 16,
            reserved: 24,
        });
    }
}
