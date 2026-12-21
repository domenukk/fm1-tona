//! Exact heap byte audit for `tona-core` (`tonband 0.2.2` nodes + `TonaSystem`).
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

struct CountingAlloc;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: Delegates directly to std::alloc::System with unchanged layout/pointer contracts.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: Caller guarantees non-zero valid layout per GlobalAlloc contract.
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            let cur = LIVE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            let mut pk = PEAK.load(Ordering::Relaxed);
            while cur > pk {
                match PEAK.compare_exchange_weak(pk, cur, Ordering::Relaxed, Ordering::Relaxed) {
                    Ok(_) => break,
                    Err(v) => pk = v,
                }
            }
        }
        p
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Caller guarantees ptr was allocated by this allocator with the same layout.
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
    }
}

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

fn measure<T>(name: &str, f: impl FnOnce() -> T) -> (T, usize, usize) {
    let base_live = LIVE.load(Ordering::Relaxed);
    PEAK.store(base_live, Ordering::Relaxed);
    let val = f();
    let live = LIVE.load(Ordering::Relaxed).saturating_sub(base_live);
    let peak = PEAK.load(Ordering::Relaxed).saturating_sub(base_live);
    println!(
        "{name:<30} live={live:>8} B ({:6.2} KiB)  peak={peak:>8} B ({:6.2} KiB)",
        live as f64 / 1024.0,
        peak as f64 / 1024.0
    );
    (val, live, peak)
}

#[test]
fn heap_audit_report() {
    use tonband::buffer_pool::AudioBufferPool;
    use tonband::graph::GraphNode;
    use tonband::modules::{
        bitcrusher::BitcrusherNode,
        drum_machine::DrumMachineNode,
        fm::FmSynthNode,
        poly_synth::PolySynthNode,
        sampler::SamplerNode,
        synth::SynthNode,
    };
    use tona_core::audio_graph::{AuxDelayNode, MasterLimiterNode, PerformFxNode, TapeWarmthNode};
    use tona_core::gfx::TonaGfx;
    use tona_core::hwdsp::HwEqNode;
    use tona_core::plate_reverb::PlateReverbNode;
    use tona_core::types::{BLOCK_FRAMES, FS, GlobalState, MasterParams};
    use tona_core::TonaSystem;

    let sr = f64::from(FS);
    let mut total_live = 0usize;

    let (_p0, l, _) = measure("AudioBufferPool::default()", AudioBufferPool::default);
    total_live += l;
    let (_n1, l, _) = measure("SamplerNode::new_embedded(3)", || {
        let mut n = Box::new(SamplerNode::new_embedded(3));
        n.activate(sr, BLOCK_FRAMES);
        n
    });
    total_live += l;
    let (_n2, l, _) = measure("PolySynthNode::new(3)", || {
        let mut n = Box::new(PolySynthNode::new(3));
        n.activate(sr, BLOCK_FRAMES);
        n
    });
    total_live += l;
    let (_n3, l, _) = measure("DrumMachineNode::new()", || {
        let mut n = Box::new(DrumMachineNode::new());
        n.activate(sr, BLOCK_FRAMES);
        n
    });
    total_live += l;
    let (_n4, l, _) = measure("SynthNode::new(2)", || {
        let mut n = Box::new(SynthNode::new(2));
        n.activate(sr, BLOCK_FRAMES);
        n
    });
    total_live += l;
    let (_n5, l, _) = measure("FmSynthNode::new(1)", || {
        let mut n = Box::new(FmSynthNode::new(1));
        n.activate(sr, BLOCK_FRAMES);
        n
    });
    total_live += l;
    let (_f1, l, _) = measure("BitcrusherNode::default()", || {
        let mut n = Box::new(BitcrusherNode::default());
        n.activate(sr, BLOCK_FRAMES);
        n
    });
    total_live += l;
    let (_m1, plate_live, _) = measure("PlateReverbNode (host 1.0x)", || {
        let mut n = Box::new(PlateReverbNode::new_aux_wet());
        n.activate(sr, BLOCK_FRAMES);
        n
    });
    total_live += plate_live;
    let (_m2, l, _) = measure("AuxDelayNode::new()", || {
        let mut n = Box::new(AuxDelayNode::new());
        n.activate(sr, BLOCK_FRAMES);
        n
    });
    total_live += l;
    let (_m3, l, _) = measure("PerformFxNode::new()", || {
        let mut n = Box::new(PerformFxNode::new());
        n.activate(sr, BLOCK_FRAMES);
        n
    });
    total_live += l;
    let (_m4, l, _) = measure("TapeWarmthNode::new()", || {
        let mut n = Box::new(TapeWarmthNode::new());
        n.activate(sr, BLOCK_FRAMES);
        n
    });
    total_live += l;
    let (_m5, l, _) = measure("HwEqNode::new()", || {
        let mut n = Box::new(HwEqNode::new(MasterParams::default()));
        n.activate(sr, BLOCK_FRAMES);
        n
    });
    total_live += l;
    let (_m6, l, _) = measure("MasterLimiterNode::new()", || {
        let mut n = Box::new(MasterLimiterNode::new());
        n.activate(sr, BLOCK_FRAMES);
        n
    });
    total_live += l;
    let (_g, l, _) = measure("TonaGfx::new() [4bpp]", TonaGfx::new);
    total_live += l;
    let (_s, l, _) = measure("GlobalState::new() [32-step]", GlobalState::new);
    total_live += l;

    println!(
        "--- Sum of components (no kit): {total_live} B ({:.2} KiB) ---",
        total_live as f64 / 1024.0
    );
    drop((
        _p0, _n1, _n2, _n3, _n4, _n5, _f1, _m1, _m2, _m3, _m4, _m5, _m6, _g, _s,
    ));

    // Measure full TonaSystem + 32 blocks
    let base_live = LIVE.load(Ordering::Relaxed);
    PEAK.store(base_live, Ordering::Relaxed);
    let mut sys = TonaSystem::new_boxed();
    sys.state.playing = true;
    let mut block = [[0i32; 2]; BLOCK_FRAMES];
    for _ in 0..32 {
        sys.render_block_q23(&mut block);
    }
    let full_live = LIVE.load(Ordering::Relaxed).saturating_sub(base_live);
    let full_peak = PEAK.load(Ordering::Relaxed).saturating_sub(base_live);

    // Host kit is 8 * 8192 * 2 * 4 B = 524,288 B; FM-1 kit is mono 45,056 B.
    let host_kit_bytes = 8 * 8192 * 2 * 4;
    let target_kit_bytes = (1536 + 1536 + 768 + 1536 + 1536 + 768 + 1024 + 2560) * 4;
    let kit_delta = host_kit_bytes - target_kit_bytes;
    // Target plate slab is i16 (0.5x) at 0.55x scale => 0.275x host bytes.
    let plate_delta = plate_live - (plate_live * 55 / 200);
    let est_embedded_live = full_live.saturating_sub(kit_delta + plate_delta);
    let est_embedded_peak = full_peak.saturating_sub(kit_delta + plate_delta);

    println!(
        "TonaSystem host:     live={full_live:>8} B ({:.2} KiB)  peak={full_peak:>8} B ({:.2} KiB)",
        full_live as f64 / 1024.0,
        full_peak as f64 / 1024.0
    );
    println!(
        "Est FM-1 embedded:   live={est_embedded_live:>8} B ({:.2} KiB)  peak={est_embedded_peak:>8} B ({:.2} KiB)",
        est_embedded_live as f64 / 1024.0,
        est_embedded_peak as f64 / 1024.0
    );
    assert!(
        est_embedded_peak <= 375 * 1024,
        "Estimated FM-1 heap peak {} B exceeds 375 KiB budget!",
        est_embedded_peak
    );
}
