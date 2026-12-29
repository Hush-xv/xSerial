//! Release-only replay of in-memory fixtures. Instrument allocations in a separate binary.
use anyhow::{Result, ensure};
use std::{fs, hint::black_box, path::Path, time::Instant};
use trice_protocol::{Decoder, Dictionary, Framing};

#[cfg(feature = "allocation-count")]
mod measure {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    pub fn count() -> usize {
        CALLS.load(Relaxed)
    }
    #[global_allocator]
    static ALLOC: Counting = Counting;
    struct Counting;
    // SAFETY: forward the allocator contract unchanged. Never allocate in the counters.
    unsafe impl GlobalAlloc for Counting {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            CALLS.fetch_add(1, Relaxed);
            unsafe { System.alloc(layout) }
        }
        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            CALLS.fetch_add(1, Relaxed);
            unsafe { System.realloc(ptr, layout, size) }
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            unsafe { System.dealloc(ptr, layout) }
        }
    }
}
#[cfg(not(feature = "allocation-count"))]
mod measure {
    pub fn count() -> usize {
        0
    }
}

fn main() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let dict = Dictionary::parse(
        String::new(),
        &fs::read(root.join("til.json"))?,
        &fs::read(root.join("li.json"))?,
    )?;
    println!("case,round,bytes,records,ns,p50_ns,p95_ns,p99_ns,first_ns,allocations");
    for (name, folder, mode, rows) in [
        ("none", "STATIC-NONE", Framing::None16, 252),
        ("cobs", "STATIC-COBS", Framing::Cobs16, 252),
        ("tcobs", "STATIC-TCOBS", Framing::Tcobs16, 252),
        ("auto", "STATIC-TCOBS", Framing::Auto, 252),
        ("wave8", "WAVE", Framing::Tcobs16, 799),
        ("seq", "SEQ", Framing::Tcobs16, 10253),
        ("display", "SEQ", Framing::Tcobs16, 10253),
    ] {
        let data = fs::read(root.join(folder).join("capture.bin"))?;
        let runs = if cfg!(feature = "allocation-count") {
            1
        } else {
            100_000usize.div_ceil(rows)
        };
        let watch = name == "wave8";
        let display = name == "display";
        let rounds = if cfg!(feature = "allocation-count") {
            1
        } else {
            5
        };
        for round in 0..=rounds {
            let mut lat = Vec::with_capacity(runs * data.len().div_ceil(4096));
            let mut first = Vec::with_capacity(runs);
            let mut count = 0;
            let calls = measure::count();
            let start = Instant::now();
            for _ in 0..runs {
                let begin = Instant::now();
                let mut d = Decoder::new(mode);
                if watch {
                    d.watch = (1108..=1115).collect();
                }
                let mut initial = true;
                for batch in data.chunks(4096) {
                    let t = Instant::now();
                    d.feed(black_box(batch), &dict, |e, _| {
                        ensure!(e.level != "RAW", "{name} {}", e.message);
                        if initial {
                            first.push(begin.elapsed().as_nanos());
                            initial = false;
                        }
                        if display {
                            black_box(e.summary_len());
                            black_box(e.row_text());
                        }
                        count += 1;
                        black_box(e);
                        Ok(())
                    })?;
                    lat.push(t.elapsed().as_nanos());
                }
                ensure!(d.consumed() == data.len(), "{name}: incomplete");
            }
            let ns = start.elapsed().as_nanos();
            let allocs = measure::count() - calls;
            ensure!(
                count == runs * rows && first.len() == runs,
                "{name}: {count} rows"
            );
            if round == 0 {
                continue;
            }
            first.sort_unstable();
            lat.sort_unstable();
            let p = |q| lat[(lat.len() - 1) * q / 100];
            println!(
                "{name},{round},{},{count},{ns},{},{},{},{},{allocs}",
                data.len() * runs,
                p(50usize),
                p(95),
                p(99),
                first[runs / 2]
            );
        }
    }
    Ok(())
}
