# cnf-ports build: the AMD-fixes build (amd-fixes-on-e976492) + switches ported from the cnf-extras package
# (branch cnf-ports). Same translator as the AMD-fixes build, so it shares cache\ and shader-replace\.
# Each switch below can be turned off alone by putting a # in front of its line.
# (branch amd-fixes-on-e976492): bin\larp-amdfix.exe with its own cache\ and bin\shader-replace\
# (saves and settings in data\ are shared).
# Starts the game with the program in this folder, in its window, and waits for it to end. Started by
# series-x.cmd (the game sees an Xbox Series X) and series-s.cmd (which passes -SeriesS); both hand on
# -Intro, which keeps the game's intro video.
#
# The game's folder is read from game-dir.txt (configure.cmd writes it), the frame-rate cap and the
# stream budget from options.ini, both in the package's folder, at each launch. The shader cache, the
# game's saves and settings, and the log stay there too: cache\, data\, logs\play.log (written anew at
# each launch).
param([switch]$Intro, [switch]$SeriesS, [switch]$CpuSample, [switch]$Prewarm, [switch]$RrProbe, [switch]$RrSnapshot, [switch]$RrSnapshotPreload, [switch]$ShadowProbe, [switch]$GiProbe, [switch]$Ports, [string]$RrStability, [string]$Exe, [string]$EnvFile, [string]$LogName)
$ErrorActionPreference = 'Stop'
$bin = $PSScriptRoot
$here = Split-Path -Parent $bin
$larp = Join-Path $bin 'larp-cache-test.exe'
# -Ports (series-x-ports.cmd): bin\larp-ports.exe, the build with ports from the other builds
# (branch ports/other-builds-20261209): tile mappings behind copies, pipeline skip, hitch line,
# save flush at exit, mission-safe weather; 1.3.1 FOV/weather/screen-effect rows; frontier RC8's texture bias,
# shadow wait and SSR squares fix. Same cache\ as the build above; the SSR fix retranslates six programs, so
# run series-x-ports.cmd -Prewarm once after a new larp-ports.exe.
if ($Ports) { $larp = Join-Path $bin 'larp-ports.exe' }
# -Exe name.exe (bench.ps1): another program in bin\, with the -Ports switches.
if ($Exe) { $larp = Join-Path $bin $Exe; if (-not (Test-Path -LiteralPath $larp)) { throw "no $larp" } }

$gameFile = Join-Path $here 'game-dir.txt'
if (-not (Test-Path $gameFile)) { throw 'no game-dir.txt: run configure.cmd first' }
$gameDir = (Get-Content $gameFile -TotalCount 1).Trim().Trim('"')
$title = @('game_scarlett_master.exe', 'game.exe') |
    ForEach-Object { Join-Path $gameDir $_ } |
    Where-Object { Test-Path $_ } |
    Select-Object -First 1
if (-not $title) { throw "no game_scarlett_master.exe or game.exe in ${gameDir}: run configure.cmd again" }

# options.ini: `key = value` lines, `;` starts a comment. A key left out keeps the value below.
$ini = Join-Path $here 'options.ini'
$opt = @{ frame_rate = '60'; stream_budget = 'default'; upscaler_scale = 'default' }
if (Test-Path $ini) {
    foreach ($line in Get-Content $ini) {
        $t = ($line -replace '[;#].*$', '').Trim()
        if (-not $t) { continue }
        $k, $v = $t -split '=', 2 | ForEach-Object { $_.Trim().ToLowerInvariant() }
        if ($null -eq $v -or -not $opt.ContainsKey($k)) { throw "${ini}: not an option: $line" }
        $opt[$k] = $v
    }
}
if ($opt['frame_rate'] -notin '30', '40', '60') {
    throw "${ini}: frame_rate is 30, 40 or 60, not $($opt['frame_rate'])"
}
if ($opt['stream_budget'] -notmatch '^(default|[1-9][0-9]{0,6})$') {
    throw "${ini}: stream_budget is default or a number of MB (as 2000), not $($opt['stream_budget'])"
}
if ($opt['upscaler_scale'] -ne 'default' -and $opt['upscaler_scale'] -notmatch '^(0?\.[0-9]+|1(\.0+)?)$') {
    throw "${ini}: upscaler_scale is default or a number in 0.33..1.0, not $($opt['upscaler_scale'])"
}

# Only these switches: none taken over from the shell this is started in.
Get-ChildItem env:LARP_* | ForEach-Object { Remove-Item "env:$($_.Name)" }
$env:LARP_CACHE_DIR = Join-Path $here 'cache'
$env:LARP_DATA_DIR = Join-Path $here 'data'
$env:LARP_SHADER_REPLACE = Join-Path $bin 'shader-replace'
$env:LARP_FRAME_RATE = $opt['frame_rate']
if ($opt['upscaler_scale'] -ne 'default') { $env:LARP_UPSCALER_SCALE = $opt['upscaler_scale'] }
$env:LARP_DLSS_PATH = Join-Path $bin 'dlss'
$env:LARP_FSR_PATH = Join-Path $bin 'fsr'
$env:LARP_DS_TRIGGERS = '1'
$env:LARP_PROMPTS = 'auto'
$env:LARP_TRAINER = '1'
$env:LARP_OWNED = '9PN4LLBR8RCH,9PLVSSH8849X'
# Every pipeline the game has drawn before is made at the menu (longer menu load, no freeze
# at world entry while they are loaded one by one).
$env:LARP_PRELOAD_HOT_MAX = 'all'
# Leave off: '1' DEFERS cached compute pipelines to their first dispatch (fewer made at the menu, more hitching in play).
# $env:LARP_DEFER_CACHED_COMPUTE = '1'
# --- cnf-extras ports (all off unless set here) ---
# Views of per-frame memory named by a ring, not a shape kept for the run: no shape-table exhaustion
# around minute 8. A line a minute says the counts (gone / gone_verify / differ must stay 0).
$env:LARP_VIEW_SHAPES = '1'
# 128 MiB upload and card heaps made ahead on a worker, so none is made on demand in play.
$env:LARP_HEAP_AHEAD = '1'
# Small title buffer copies made ahead on a worker at view-write time (cnf-extras).
$env:LARP_BUFFER_AHEAD = '1'
# Heap and placed-buffer creations timed; each of 20 ms+ said in the log (report only).
# $env:LARP_HOST_STALL = 'report'
# Guard on the title's 16-bit record-set overflow (checks the game's bytes first; refuses on another build).
$env:LARP_RECSET_GUARD = '1'
$env:LARP_HOOK_CATCH = '1'
# Card waits in 1 s slices: a removed device or a 30 s wait ends the run with a reason instead of hanging.
$env:LARP_CARD_WAIT = '1'
# antilag2-fg test build: Anti-Lag 2 on, also while FSR frame generation runs (AMD SDK end-of-frame and frame-type signals).
$env:LARP_ANTILAG2 = '1'
# Anti-Lag 2's frame-generation signals while FSR frame generation runs (AMD SDK end-of-frame and frame-type markers).
$env:LARP_ANTILAG2_FG = '1'
# FSR frame generation presented by AMD's own frame-generation swap chain, which paces the generated frames.
$env:LARP_FSR_FG_PROXY = '1'
# FSR 4's frame generation (4.0.2) on that swap chain: fewer shadow, particle and edge artifacts than 3.1.
# Cards whose runtime refuses it fall back to FSR 3.1's frame generation by themselves.
$env:LARP_FSR_FG_VERSION = '4.0'     # 2026-12-10: FSR 4's ML frame generation by default. 'default' = with LARP_FSR_FG_PROXY=1 FSR 3.1's FG (3.1.6: the fork's car/screen-edge FG fixes work); '4.0' = FSR 4's FG (4.0.2, ran fine on the 3.1 swap chain 2026-12-10, same fps), those fixes off (switching costs no re-prewarm)
$env:LARP_FSR_FG_UI = '1'            # 2026-12-10: the HUD goes to AMD's FG swap chain as its own UI texture, laid sharp over every real and generated frame (needs the bench/harness-20261210 build or newer; older exes ignore it)
$env:LARP_FSR_FG_SWAPCHAIN_VERSION = '4.0'  # 2026-12-10: AMD's 4.0 presenter = driver-assisted frame pacing (automatic: Adrenalin 26.10.1+, borderless/exclusive fullscreen, VSync off, inside the VRR range). Bench: frame-to-frame pacing 0.13 ms vs 1.17 ms on 3.1, +3% frames shown, no crash. A device removal was once reported on RDNA 4: if the GPU crashes with FG on, comment this line out (back to 3.1)
# Intel XeSS (F10 upscaler; LARP_XESS_FG=2 for its frame generation): put Intel's libxess*.dll and libxell.dll in bin\xess.
$xess = Join-Path $bin 'xess'
if (Test-Path -LiteralPath (Join-Path $xess 'libxess.dll')) { $env:LARP_XESS_PATH = $xess }
# A submission's lists sent in groups as each is prepared (about 0.5 ms earlier on the GPU).
$env:LARP_SEND_AS_PREPARED = '1'
# The game's 30 s watchdog fed while one of LARP's own waits is open (never for the game's own hangs).
$env:LARP_FEED_ON_STALL = '1'
# Render and recording threads raised to the job pools' priority (the core-reserve half needs a hybrid CPU).
$env:LARP_RECORD_SIDE = '1'
$env:LARP_RECORD_SIDE_PARTS = 'priority'
# Disable mip-drain cap so world textures stream in at full speed.
$env:LARP_MIPS_BUDGET_MS = '0'
# -CpuSample (series-x-fp16-cpusample.cmd): where the processor time goes, by function and thread,
# for 60 s starting 3 min after launch (be in the world, at a spot that runs slow, by then).
# Summary in the log; counts in logs\cpu-sample-fp16.txt.
if ($CpuSample) {
    $env:LARP_CARD_TIMES = '1'
    $env:LARP_CPU_SAMPLE = '250'
    $env:LARP_CPU_SAMPLE_FROM = '180'
    $env:LARP_CPU_SAMPLE_SECONDS = '60'
    $env:LARP_CPU_SAMPLE_OUT = Join-Path (Join-Path $here 'logs') 'cpu-sample.txt'
}
# Optional A/B switches (off by default unless noted):
$env:LARP_FEED_DIRECT = '1'       # #1931 direct-write fed heap over GPU_UPLOAD (needs SAM/ReBAR; falls back to copies without)
$env:LARP_UNIFORM_LOADS = '1'       # #1001 AMD scalar compute loads (shader-cache change)
# $env:LARP_RESIDENCY_PRIORITY = '0'# #1450 WDDM residency priorities (on by default; Low sysmem tier omitted)
# $env:LARP_FG_CAR_FIX = '0'        # #1784 FSR 4.0.2 FG car disocclusion fix (on by default; also _CAR_SHADOW, _EDGE_FIX)
# $env:LARP_MFG_UNLOCKER = '1'
# $env:LARP_HDR = '1'               # #2046/#2051 HDR10 output (also toggleable in F10)
$env:LARP_WORLD_MENU = '1'          # #2109 F10 World page (weather, time, vehicle spawn, player/vehicle)
$env:LARP_MIP_BIAS = '-1.585'    # 2026-12-10: Quality (upscaler_scale 0.667), FSR 4 docs "Mipmap biasing": log2(render/display) - 1.0 = -1.58 at Quality; was -0.415 for 0.75. Not used with -Ports (cleared below: that build passes the game's own -1.585 through). Old note: log2(1920/2560), FSR at 1920x1088 -> 2560x1440. auto-soft stayed +0: the title makes its samplers before the upscaler exists. Change with the render size; was 'auto-soft'  # #2018 AMD FSR formula log2(render/display): -0.585 at quality. NOT '1' (that is +1.0, blurrier)
$env:LARP_MEM_LOG = '1'             # #2073 10s VRAM breakdown + DXGI budget overrun logging (on: tracking the dressing-room slowdown; runtime-only, no re-warm)
$env:LARP_CLASSIFY_UINT = '0'       # TEST (character trails, upstream #2908): shadow/raster tile classifiers as before v1.2.0. Trails gone = classifiers are the cause. Remove this line to go back (changes 3 shaders: re-prewarm)
# v1.2.4 opt-in ports (off until tested on more cards; each is one switch):
$env:LARP_MESH_EXACT = '1'           # exact mesh shader vertex/primitive counts (shader-cache change; jaxe: got past AMD device losses in mesh draws)
$env:LARP_F16_NATIVE = '1'          # shorter bit-exact f32->f16 narrowing (shader-cache change)
# The card decides two switches below: RX 6000 (RDNA 2) is not yet confirmed with LARP_KILLS_GO_ON,
# and LARP_CASTABLE_FORMATS is for RDNA 4 (RX 9000) only.
$gpuNames = try { (Get-CimInstance Win32_VideoController -ErrorAction Stop | ForEach-Object Name) -join '; ' } catch { '' }
$rdna2 = $gpuNames -match 'RX 6\d{3}'
$rdna4 = $gpuNames -match 'RX 9\d{3}'
if (-not $rdna2) { $env:LARP_KILLS_GO_ON = 'all' }  # PR #3535: no dark stair-stepped outlines above tree canopies (#3027; shader-cache change)
$env:LARP_FEED_MERGE = '1'          # fed-heap uploads planned as disjoint spans before copy-queue submission
$env:LARP_BCPACK_AVX2 = '1'         # AVX2 texture-decoder arithmetic
$env:LARP_DSTORAGE_WORKERS = '8'    # 8 workers (down from 12) to reduce contention with the 8 recording threads
$env:LARP_JOIN_WAKE = '1'           # wake job workers when the main thread waits on a task graph (20-40 ms frame jumps)
$env:LARP_RANGE_LOCK = '1'          # fixes a range-allocator race that hangs the frame until the 30 s watchdog
$env:LARP_VIEW_FINISH_GUARD = '1'   # fixes an endless view-finish probe that ends in the 30 s watchdog
$env:LARP_FILES_BUFFERED = '1'      # title's read-only file opens go through the Windows file cache (32 GB RAM)
# --- performance defaults (tuned on RX 9070 XT 16 GB / Ryzen 5 7500F / 32 GB / NVMe / 2560x1440 144 Hz) ---
# Below-4K monitor: the game outputs at the monitor's size instead of 3840x2160 scaled down, render size kept
# (2560x1440 -> render 1920x1088). Does nothing when options.ini's upscaler_scale or a resolution is set.
$env:LARP_MATCH_MONITOR = '1'
$env:LARP_DSTORAGE_IO = 'handles'   # a file handle per DirectStorage worker: reads side by side on NVMe (was only set for -CpuSample)
$env:LARP_COPY_SLAB = '1'           # buffer copies placed in 64 MiB heaps: no 30-190 ms hitches from committed-buffer creation on AMD
$env:LARP_KEEP_WORLD_LOAD = '1'     # keep the pipelines made during the world load (no ~1.6 s frame at world entry)
$env:LARP_EVEN_PACING = '1'         # no catch-up frames after a slow one (frame generation shows those as judder)
$env:LARP_AUDIO_LOCK = '1'          # APU heap pages kept resident (no audio misses after long sessions; 32 GB RAM)
$env:LARP_DSTORAGE_PRIORITY = '0'  # MiniXS rc.4: DirectStorage workers at normal priority (unset = below normal); streaming keeps up on 8 cores
$env:LARP_AUDIO_OFFLOAD = '1'      # MiniXS: Opus decode (APU) and convolution reverb (DSP) on their own threads, off the title's mixer thread
# $env:LARP_APU_THREADS = '4'      # APU decoder threads (1..16); LARP_DSP_THREADS = '2' (1..8)
# $env:LARP_DSP_GAIN = '0.5'       # scale DSP reverb gains (0..4, default 1); try 0.5 if reverb sounds hot or clips
$env:LARP_RDNA_FLOAT = '0xf'       # 2026-12-10 bench: +1%, no visible change. Translator: default 0xd (exact RDNA max/min/med3/fract); 0xf adds legacy multiply (can give -0 for +0). Shader-cache change: comment out to go back
$env:LARP_ASYNC_COMPUTE = '0'       # 2026-12-10 bench: async compute off, +7-9% fps on RX 9070 XT (the only clear win of the switch sweep)
$env:LARP_SHARPENING = '0.4'        # 2026-12-10 bench: FSR's own sharpening (was off), +5-7% measured detail, no fps cost. Locks F10's sharpening row; 0..1
# AMD FSR Ray Regeneration on the reflections (RX 9000, bin\fsr\amd_fidelityfx_denoiser_dx12.dll), in place
# of the game's spatial filter. Test build: SPLIT=1 keeps the game's own result on the left half of the screen.
if ($rdna4) {
    # $env:LARP_FSR_RR = '1'          # off for normal play (GPU-bound at ~40 fps in dense areas); uncomment both to test again
    # $env:LARP_FSR_RR_SPLIT = '1'
    # $env:LARP_FSR_RR_VIEW = 'noisy'   # the raw input instead (to check what goes in); 'weight' = the blend mask
    # Sharpness: half AMD's default kernel relaxation and stability bias, roughness x0.75 for the denoiser.
    $env:LARP_FSR_RR_SHARP = '1'
    # Test: the game's reflection hit distance read as centimetres (1 = as stored). Reflections that lag
    # behind in motion point at a wrong distance.
    # Hit distance: the game's own (X channel, read from its shaders: distance along the ray, -1 = miss). 'y' = the old source (it is the ray's pdf, not a distance)
    # $env:LARP_FSR_RR_HIT = 'y'
    # $env:LARP_FSR_RR_SUBPIXEL = '0'        # 1 (default): guide inputs at the full-size pixel each ray was traced from (the game's ray word); 0 = 2x2 top left, as before
    # Only with HIT = 'y':
    # $env:LARP_FSR_RR_HIT_SCALE = '0.01'
    # $env:LARP_FSR_RR_INF_HIT = 'depth'
    # Finer control (each wins over SHARP; the log line 'FSR Ray Regeneration: settings' shows the defaults):
    $env:LARP_FSR_RR_ROUGH_SCALE = '0.5'     # 0.1..1: lower = narrower filter on glossy paint and glass (SHARP alone: 0.75)
    # $env:LARP_FSR_RR_UPSCALE = 'bilinear'  # the half-size result to full size: 'cubic' (default, edge-aware Catmull-Rom) or 'bilinear' (before)
    # $env:LARP_FSR_RR_UPSHARP = '0.35'      # 0..1 after the upscale, limited to the local range (SHARP alone: 0.35; 0 = off)
    # $env:LARP_FSR_RR_KERNEL = '0.5'        # Gaussian kernel relaxation (lower = sharper, noisier)
    $env:LARP_FSR_RR_STABILITY = '0.5'       # 0..1 RR history in motion: 0 = no trailing but blurry while moving, 1 (default) = sharp but lags; 0.5 = between
    $env:LARP_FSR_RR_BYPASS_TR = '1'          # 1 (default): RR's result written past the game's reflection temporal pass (no 3x3 blur, no 25% history floor); 0 = the game's pass as before
    if ($RrStability) { $env:LARP_FSR_RR_STABILITY = $RrStability }   # -RrStability 0 (series-x-rr-stability0.cmd): this run only
}
if ($Ports) {
    # The ports build passes the game's own upscaler texture bias through (frontier 6d88d32), about -1.58 at
    # FSR's 2/3 scale: the hand-set bias above would add to it (shimmer), so it is cleared here.
    Remove-Item Env:LARP_MIP_BIAS -ErrorAction SilentlyContinue
    $env:LARP_PIPELINE_SKIP_MS = '1500'   # a draw is dropped (up to 1.5 s) while its new pipeline compiles, instead of a freeze
    $env:LARP_HITCH_MS = '40'             # each frame of 40 ms+ logged with what the layer did in it (logs\play.log, 'hitch:')
    $env:LARP_HITCH_STACKS_MS = '120'     # a frame still going after 120 ms: every thread's stack into logs\play.log.err ('hitch stacks:'), up to 6 a run
    $env:LARP_HITCH_STACKS_FROM = '45'    # ...from 45 s after the first frame
    # --- every remaining opt-in performance flag, on for one all-flags test pass (comment one out to drop it) ---
    $env:LARP_TITLE_PRIO_CLAMP = '1'      # victory-bogdy V1.6: the game's threads at above normal at most (priority inversion; their 50 ms+ frames 13-28% -> 2%)
    $env:LARP_HOST_STALL = 'report'       # which host object creations are slow (zeroed heaps? UAV buffers?) into the log
    $env:LARP_TEXTURE_AT_CACHE = '1'      # per-thread cache for texture lookups (less lock contention on the 8 recording threads)
    $env:LARP_COPY_MEMO = '1'             # per-list memo for buffer-copy lookups while binding
    $env:LARP_KEEP_USED = '1'             # pipelines drawn in earlier runs made at the menu and kept (first run only writes the list)
    $env:LARP_QUAD_PREWARM = '1'          # prewarm also makes every fade-in (quad mask) variant: re-run -Prewarm; costs RAM
    $env:LARP_WAIT_SPIN_US = '50'         # the game's waits poll 50 us before sleeping (more CPU, fewer late wakes)
    $env:LARP_ANISOTROPY = '16'         # larp-winner: the game's anisotropic samplers (2x-8x) at 16x at least; sharper roads/ground at angles
    $env:LARP_PRIORITY_BOOST = 'keep'     # GimzzyLarp default set: the game's call turning Windows' priority boost off is answered and not passed on
    $env:LARP_RT_FAST_TRACE = '1'         # GimzzyLarp: RT structures built for faster tracing (top levels, never-refitted bottom levels)
    $env:LARP_RT_STRUCT_CACHE = '1'       # GimzzyLarp: a reloaded RT structure with the same inputs reuses the built one ('verify' to check it)
    $env:LARP_DSTORAGE_PREFETCH_MB = '6144' # GimzzyLarp: 1st run records reads, later runs preload 6 GB of them into the file cache
    # $env:LARP_ALIAS_SHARE = '1'         # OFF 2026-12-10: the water / grass hue. jaxe: alias pool copies share memory on 16 GB cards too (RX 9070 XT: -650 MB VRAM, -760 MB RAM)
    $env:LARP_STREAM_AUTO = '1'           # jaxe: streaming pool starts at the floor and grows only when full and the card has room
    $env:LARP_STREAM_FLOOR_MB = '3600'    # jaxe's floor for Series X files (2000 left ground and trees missing)
    $env:LARP_LOAD_RESET = '1'            # jaxe: frame reset 5 s after a load (cures post-load shadow/light flicker; one hitch)
    $env:LARP_VIGNETTE = 'off'; $env:LARP_NO_VIGNETTE = '1'  # no vignette (taste): jaxe's radial overlay off in the replaced final pass + the fork's edge-darkening patch in the other composite variants
    # LARP_AMD_LEAVE_OUT is on by itself on AMD (3 crash draws left out); '=off' draws them
    # $env:LARP_OWNED_SLAB = '0'          # only if the GPU freezes right after the world loads
    # On by themselves in this build (from harp); uncomment one to A/B it off:
    # $env:LARP_ASYNC_COMPUTE = '0'       # async compute off with the 8 recording threads, as before
    # $env:LARP_RECORD_ORDER = '0'        # recording tasks taken as queued instead of longest first
    # $env:LARP_OPT_FENCE_WAIT = '0'      # upstream #4477: the game's fence spin back instead of WaitOnAddress
    # Left off on purpose: LARP_PIPELINE_WAIT_MS (frame waits for compiles, works against SKIP_MS),
    # LARP_DEFER_CACHED_COMPUTE (more hitching in play), LARP_KEEP_GRAPHICS_PIPELINES (needs 64 GB RAM),
    # LARP_DEFER_DISCARDS (RDNA 2 only), LARP_GPU_TIMING / LARP_PIX / LARP_D3D12_DRED (debug, slow).
    # LARP_TILES_AFTER_COPIES is on by itself in this build ('0' turns it off).
    # $env:LARP_WEATHER_FIX = '1'         # older sov87 dynamic weather fix (keeps mission weather); not with the line below (it gives way to this one)
    $env:LARP_WEATHER_VERIFIED = '1'      # 2026-12-10 on: upstream 1.3.1's verified weather fix, the newest (expired holds, weather locks scripts leave, the story chapter's season; also F10 > Weather fix). Not with LARP_WEATHER_FIX or LARP_WEATHER=chapters
}
# Experimental (each one alone can be commented out if something looks wrong):
if ($rdna4) { $env:LARP_CASTABLE_FORMATS = '1' }  # RDNA 4 DCC: written sRGB textures typed + castable instead of typeless (falls back if the driver refuses)
$env:LARP_DESCRIPTOR_STRIPES = '1'  # up to 1,024 hashed descriptor-slot locks instead of 64 (8 recording threads)
$env:LARP_MEMORY_ORPHANS = '1'      # free host copies of buffers the game freed after 8 idle frames (less card memory held)
# $env:LARP_WEATHER_FIX = '1'        # dynamic weather and season fixes
$env:LARP_NO_AIM_VIGNETTE = '1'     # 2026-12-10 on: no vignette / exposure re-meter when aiming or moving fast (VI-Patch spot-meter patch, byte-checked); fixes the aim stutter
# $env:LARP_NO_LENS_FLARE = '1'      # no lens flares (taste; VI-Patch)
# $env:LARP_LUMASHARPEN = '0.5'      # 0..3; $env:LARP_VIBRANCE = '0.2' # -1..1

# -RrProbe (series-x-rrprobe.cmd): Ray Regeneration research run. The diagnostics exe (bin\larp-diag.exe)
# with the pass recorder on the game's ray-traced reflection passes: in game, look at reflections
# (cars, glass, wet road), press F8, wait about 2 s, press F8 again. Saved in data\record-toggle-<frame>\.
if ($RrProbe) {
    $larp = Join-Path $bin 'larp-diag.exe'
    if (-not (Test-Path -LiteralPath $larp)) { throw "no $larp (the diagnostics build)" }
    $env:LARP_RECORD = @(
        '7168dd781ca7efb9', # CS_RayPrePass_Opaque_SSR
        'd2b169b82f67ec5b', # CS_RayPrePass_Alpha
        '2cc4c197ee29e291', # CS_Tiling_Generate_Opaque
        '03e3e26783a5799b', # CS_RayBudgeting_Cull_RayBinning
        'dd411d22d78b3625', # CS_GenerateRayBins
        '2809db6c31de483d', # CS_GenerateRayBinOffsets
        '9d1d228b02e56a96', # CS_GenerateRayBinOffsets
        'a1bf269d5b19f025', # CS_SortRayTiles
        'be59cd593738e557', # PPR_Raytrace (the reflection trace)
        '6d7fe7745ab9c6d8', # RaytraceVBuffer_RayBinning_ShaderBinning_Mixed_WithFar
        '3592426e3e9142d8', # Primary_GatherVBuffer_WithFar
        '36f04a4ed0ad1d9b', # GatherAlphaVBuffer_WithFar
        '34992f2b65a789a5', # TemporalResolve1_Alpha
        '71883e40620a567a', # TemporalResolve2_Opaque_FrameStatistics
        '63381c3250b287fa', # SpatialFilter_Std
        'ff6fdf23ce0b9048'  # SpatialFilter
    ) -join ','
    $env:LARP_RECORD_FIRST = '2'          # the first 2 executions of each a frame, in full
    $env:LARP_RECORD_COPIES = '512'       # texture copies a frame (16 programs, several textures each)
    $env:LARP_RECORD_TOGGLE_GB = '12'     # stop by itself after 12 GB, if F8 is left on
    $env:LARP_CARD_TIMES = '1'            # per-pass GPU times in the log
}
# -ShadowProbe (series-x-shadowprobe.cmd): shadow trail research run. The diagnostics exe with the pass
# recorder on the game's shadow-mask passes (trace, mask, tile classifier, temporal denoiser and its history).
# In game: stand where a car drives past in shade, press F8 as it passes, wait about 1 s, press F8 again.
# Saved in data\record-toggle-<frame>\. Each pass's textures before and after it, frame by frame.
# -GiProbe (series-x-giprobe.cmd): the same trail research on the indirect diffuse (GI) chain, which keeps
# history across frames (the sun shadow mask above does not). Same F8 routine as -ShadowProbe.
if ($GiProbe) {
    $larp = Join-Path $bin 'larp-rr-diag.exe'
    if (-not (Test-Path -LiteralPath $larp)) { throw "no $larp (the diagnostics build)" }
    $env:LARP_RECORD = @(
        '34fb51b8a0312e82', '2bed88a03a2f5558', '2fc5d11ece80c884', '5053352ac4370ca1', 'cf76630573822d04', '3b4f6eb5edb79848', # CS_ScreenProbes_TemporalResolve*
        '280ca1bc1c661b09', '4ffbe3ba14ce55f2', '6f2179fb967ad15a', '6a6ba6d64dfab671', '50d8d611c254e5ed', 'd0e2a82c01b3fdf1', '2dc364df5d3278b8', 'd19c3febe49c9d35',
        'fbfcd5cf080a1ed0', 'dcfecfae48dceed5', '6f6258015564a908', '743d27046a4314fb', '1990de5f0da40d2e', 'c940b98b5601d7a8', '940c2635dc1312f4', '20b29129b7ef19a1', # CS_FinalGather_*
        'bf4104c24fc71d49', # CS_TemporalResolve
        'df5831eb7400953d', # CS_SVGF_Temporal
        'fd6bee808eca9976', '117143a278e9a631', '6edbbef18c70bf09', '3811b0734e389cd6', # CS_ScreenSpaceBentCones*
        'a53a7977fe762268'  # CS_IrradianceCache_Shade
    ) -join ','
    $env:LARP_RECORD_FIRST = '1'
    $env:LARP_RECORD_COPIES = '512'
    $env:LARP_RECORD_TOGGLE_GB = '12'
    $env:LARP_CARD_TIMES = '1'
    $ShadowProbe = $true   # the diagnostics manifest and the probe log below
}
if ($ShadowProbe -and -not $GiProbe) {
    $larp = Join-Path $bin 'larp-rr-diag.exe'
    if (-not (Test-Path -LiteralPath $larp)) { throw "no $larp (the diagnostics build)" }
    $env:LARP_RECORD = @(
        '9991e29feaa26e3e', # CS_ShadowTileClassify (the v1.2.0 R32_UINT classifier)
        '2620618869072a85', # CS_RTConstantCostShadowsTileClassificationNormalCones
        '07c93bfb77fecebb', # CS_TraceShadowRays_Full (replacement shader)
        '002e93a6cc2aa355', # CS_TraceShadowRays_Half (replacement shader)
        '0e64f14fae060d04', # CS_TraceShadowRays_Quarter (replacement shader)
        '96ccb14ef981fd85', # CS_TraceShadowRays_Eighth
        'dbdbf36298727135', # CS_TraceShadowRays_FullAdaptive
        '4e816e1ef600ddcf', # CS_TraceShadowRays_Fullres
        '559d9f0184e15fe3', # CS_TraceShadowRays_Checkerboard
        'bc76c37f9fa3672b', # CS_GenerateShadowMasks
        '208e39fafbdf639d', # CS_GenerateShadowMasks_Checkerboard
        '5cf00dc39042edaf', # CS_GenerateShadowMasks_Checkerboard_NoHair
        '12b0005a30bc18a9', # CS_GenerateShadowMasks_Raytraced
        'b53dd5baea7ac7da', # CS_GenerateShadowMasks_RaytracedCheckerboard
        '2889c21328c69e58', # CS_GenerateShadowMasks_SampleHairScreenSpace
        '47608b6c13152cd1', # CS_GenerateShadowMasksCheckerboard_SampleHairScreenSpace
        '04e36794ef6fdf63', # CS_DenoiseShadowMask
        'a7ea75e2653e54d1', # CS_DenoiseShadowMaskLDS
        '1963cfb471a3cf19', # CS_DenoiseShadowMaskPacked
        '0ea6fac38d096770', # CS_DenoiseShadowMaskLDSPacked
        'b1eb5db361c10621', # CS_DenoiseShadowMaskPoissonDisc
        'c07823591d4c66c0', # CS_DenoiseShadowMaskPoissonDiscPacked
        '03546d9c50d82518', # CS_DilateDenoiseInfo
        '2f0101814913d7df'  # CS_CopyDenoiseInfo (the denoiser's history)
    ) -join ','
    $env:LARP_RECORD_FIRST = '2'          # the first 2 executions of each a frame, in full
    $env:LARP_RECORD_COPIES = '512'
    $env:LARP_RECORD_TOGGLE_GB = '12'     # stops by itself after 12 GB if F8 is left on
    $env:LARP_CARD_TIMES = '1'
}
if ($RrSnapshotPreload) {
    $RrSnapshot = $true
    $env:LARP_PRELOAD = '1'
    $env:LARP_PRELOAD_FLUSH_S = '300'
}
if ($RrSnapshot) {
    # The diagnostics build of the current denoiser: F8 records 4 consecutive frames of every
    # denoiser input and output, the game's own filtered result, AMD's debug view
    # (LARP_FSR_RR_DEBUG) and each frame's camera numbers, into data\record-toggle-<frame>\.
    $larp = Join-Path $bin 'larp-rr-diag.exe'
    if (-not (Test-Path -LiteralPath $larp)) { throw "no $larp (the RR diagnostics build)" }
    if (-not $rdna4) { throw 'The Ray Regeneration snapshot requires an RX 9000 GPU' }
    $env:LARP_LOG = 'info,larp_gpu::pipeline::manifest=debug,larp_gpu::passrec=debug,larp::hooks=debug'
    $env:LARP_RECORD = 'fsrrr'
    $env:LARP_RECORD_COPIES = '24'
    $env:LARP_FSR_RR_DEBUG = '1'
}
if ($RrProbe -or $RrSnapshot -or $ShadowProbe) {
    $manifestSuffix = if ($ShadowProbe) { 'shadowprobe' } elseif ($RrSnapshot) { 'rrsnapshot-diag' } else { 'rrprobe' }
    # The pipelines are preloaded as in a normal run (nothing is made in play). The warm manifest is the
    # build's own: the diagnostics exe keeps its manifest as warm-manifest-v1.bin.rrprobe and the normal
    # one is put back after the run (below), so neither build's start is slowed by the other's.
    $manifests = @(Get-ChildItem -LiteralPath (Join-Path $env:LARP_CACHE_DIR 'pipelines') -Directory -Filter 'blobs-*' -ErrorAction SilentlyContinue |
        ForEach-Object { Join-Path $_.FullName 'warm-manifest-v1.bin' })
    foreach ($m in $manifests) {
        if (Test-Path -LiteralPath $m) { Copy-Item -LiteralPath $m -Destination "$m.normal" -Force }
        if (Test-Path -LiteralPath "$m.$manifestSuffix") { Copy-Item -LiteralPath "$m.$manifestSuffix" -Destination $m -Force }
        elseif (Test-Path -LiteralPath $m) { Remove-Item -LiteralPath $m -Force }
    }
}
# -EnvFile (bench.ps1): KEY=VALUE lines set last, over everything above (an empty VALUE removes the key).
if ($EnvFile) {
    foreach ($line in Get-Content -LiteralPath $EnvFile) {
        if ($line -notmatch '^\s*(LARP_[A-Z0-9_]+)\s*=(.*)$') { continue }
        $k = $Matches[1]; $v = $Matches[2].Trim()
        if ($v) { Set-Item "env:$k" $v } else { Remove-Item "env:$k" -ErrorAction SilentlyContinue }
    }
}
$logs = Join-Path $here 'logs'
New-Item -ItemType Directory -Force $env:LARP_CACHE_DIR, $env:LARP_DATA_DIR, $logs | Out-Null
if ($Prewarm) {
    $log = Join-Path $logs 'prewarm.log'
    $archive = Join-Path $gameDir 'shaders.rpf'
    Write-Host "Prewarming into $env:LARP_CACHE_DIR"
    $warm = Start-Process -FilePath $larp -ArgumentList @('prewarm', '--scan', "`"$archive`"") `
        -WorkingDirectory $here -WindowStyle Hidden -Wait -PassThru `
        -RedirectStandardOutput $log -RedirectStandardError "$log.err"
    Get-Content -LiteralPath $log | Select-Object -Last 10
    exit $warm.ExitCode
}
# First launch: the package's recommended settings (every graphics setting the title's own). An existing
# settings.ini is never replaced; one with tree or imposter quality raised gets a warning (upstream #2973).
$settingsDir = Join-Path $env:LARP_DATA_DIR '7952987A'
$settings = Join-Path $settingsDir 'settings.ini'
$recommended = Join-Path $bin 'settings.recommended.ini'
if (-not (Test-Path -LiteralPath $settings)) {
    if (Test-Path -LiteralPath $recommended) {
        New-Item -ItemType Directory -Force $settingsDir | Out-Null
        Copy-Item -LiteralPath $recommended -Destination $settings
        Write-Host 'settings: recommended settings written to data\7952987A\settings.ini'
    }
} elseif (Select-String -LiteralPath $settings -Pattern '^\s*(tree_quality|imposter_quality)\s*=\s*(high|ultra)\s*$' -Quiet) {
    Write-Host 'warning: tree or imposter quality is raised in data\7952987A\settings.ini; trees can vanish while they load. Set both to default (F10).' -ForegroundColor Yellow
}
$log = Join-Path $logs $(if ($LogName) { $LogName } elseif ($RrSnapshotPreload) { 'rr-snapshot-preload.log' } elseif ($RrSnapshot) { 'rr-snapshot.log' } elseif ($GiProbe) { 'gi-probe.log' } elseif ($ShadowProbe) { 'shadow-probe.log' } else { 'play.log' })
Set-Location $here
$args_ = @('run', "`"$title`"", '--execute')
if ($SeriesS) { $args_ += @('--console', 'series-s') }
if ($opt['stream_budget'] -ne 'default') { $args_ += @('--stream-budget', $opt['stream_budget']) }
$args_ += '--'
if (-not $Intro) { $args_ += '-skipToIIS' }
Write-Host "game: $title, as an Xbox Series $(if ($SeriesS) { 'S' } else { 'X' })"
Write-Host "options.ini: $($opt['frame_rate']) frames a second, stream budget $($opt['stream_budget'])"
Write-Host "log:  $log"
# Each run's log is kept in logs\runs\ (bin\run-summary.ps1 compares them); a run whose window was closed
# before this script ended left its .err behind, kept here first.
$runs = Join-Path $logs 'runs'
New-Item -ItemType Directory -Force $runs | Out-Null
if (Test-Path -LiteralPath "$log.err") {
    Copy-Item -LiteralPath "$log.err" -Destination (Join-Path $runs ("{0}-unfinished.log" -f (Get-Item -LiteralPath "$log.err").LastWriteTime.ToString('yyyyMMdd-HHmmss')))
}
$runName = "{0}-{1}" -f (Get-Date -Format 'yyyyMMdd-HHmmss'), [IO.Path]::GetFileNameWithoutExtension($larp)
$launchWindow = if ($RrSnapshotPreload) { @{ WindowStyle = 'Hidden' } } else { @{ NoNewWindow = $true } }
$p = Start-Process -FilePath $larp -ArgumentList $args_ @launchWindow -PassThru `
    -RedirectStandardOutput $log -RedirectStandardError "$log.err"
$null = $p.Handle
$p.WaitForExit()
if ($RrProbe -or $RrSnapshot -or $ShadowProbe) {
    foreach ($m in $manifests) {
        if (Test-Path -LiteralPath $m) { Copy-Item -LiteralPath $m -Destination "$m.$manifestSuffix" -Force }
        if (Test-Path -LiteralPath "$m.normal") { Move-Item -LiteralPath "$m.normal" -Destination $m -Force }
        elseif (Test-Path -LiteralPath $m) { Remove-Item -LiteralPath $m -Force }
    }
}
Get-Content "$log.err" | Add-Content $log
Remove-Item -LiteralPath "$log.err"
Copy-Item -LiteralPath $log -Destination (Join-Path $runs "$runName.log")
Write-Host "kept: logs\runs\$runName.log"
Write-Host "exit $($p.ExitCode)"
exit $p.ExitCode



