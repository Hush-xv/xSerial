//! Same 42 streams as the CLI, exercised through Live and both XLOG encodings.
use super::*;
use trice_protocol::{Extension, Options};

#[test]
fn simulator_auto_rebind_xlog_matrix() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tools/trice-simulator/fixtures");
    let inputs = std::env::var_os("XSERIAL_SIM_FIXTURES")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| root.clone());
    let til = std::fs::read(root.join("til.json")).unwrap();
    let li = std::fs::read(root.join("li.json")).unwrap();
    let profile = Arc::new(Profile::from_parts(til.clone(), li, &dictionary::hash(&til)).unwrap());
    let tmp = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
    let mut total = 0;
    let mut elapsed = std::time::Duration::ZERO;
    let mut rows = 0;
    let mut bytes = 0;
    for entry in std::fs::read_dir(&root).unwrap() {
        let entry = entry.unwrap();
        if !entry.path().is_dir() {
            continue;
        }
        let name = entry.file_name().into_string().unwrap();
        let opts = Options {
            big: name == "BE",
            extension: Extension::Text,
            ..Default::default()
        };
        let mut p = profile.clone();
        Profile::configured(&mut p, opts).unwrap();
        let direct = !name.starts_with("DOUBLE") && !name.starts_with("RING");
        let mode = if name.ends_with("-NONE") {
            Framing::None
        } else if name.ends_with("-COBS") || name == "FIXED" {
            Framing::Cobs
        } else {
            Framing::Tcobs
        }
        .with_d16(direct);
        for file in ["capture.bin", "edges.bin", "threads.bin"] {
            if !direct && file == "threads.bin" {
                continue;
            }
            let input = std::fs::read(inputs.join(&name).join(file)).unwrap();
            let mut expected = vec![];
            Decoder::new(mode)
                .feed(&input, &p, |e, span| {
                    assert_ne!(e.level, "RAW");
                    expected.push((span, serde_json::to_vec(&e)?));
                    Ok(())
                })
                .unwrap();
            let mut live = Live::default();
            live.start();
            live.start_recording();
            live.configure(opts);
            for (i, part) in input.chunks(257).enumerate() {
                live.receive(1_700_000_000_000 + i as u64, part);
            }
            live.select(Some(p.clone())).unwrap();
            for framing in [Auto, mode, Auto] {
                live.set_framing(framing);
                let lines = live.replay_batch().unwrap();
                assert_eq!(lines.len(), expected.len(), "{name}/{file}");
                for (line, (span, event)) in lines.iter().zip(&expected) {
                    assert_eq!(&line.wire, span);
                    assert_eq!(&serde_json::to_vec(&line.event).unwrap(), event);
                }
                if framing == Auto && live.lines.is_empty() {
                    live.test_scope_batch(lines, p.clone());
                }
            }
            let snapshot = live.snapshot();
            assert_eq!(snapshot.framing, Auto);
            let start = Instant::now();
            let projected = snapshot.trace_resolved().unwrap();
            elapsed += start.elapsed();
            assert_eq!(projected.rows.len(), expected.len());
            for (row, (span, event)) in projected.rows.iter().zip(&expected) {
                assert_eq!(&row.payload, span);
                assert_eq!(
                    &serde_json::to_vec(row.event.as_ref().unwrap()).unwrap(),
                    event
                );
            }
            rows += expected.len();
            bytes += input.len();
            for compact in [false, true] {
                let path = tmp.path().join(format!("{name}-{file}-{compact}.xlog"));
                live.snapshot().save(path.clone(), compact).unwrap();
                let trace = open(&path).unwrap();
                assert_eq!(trace.rows.len(), expected.len(), "{name}/{file}");
                for (r, (span, event)) in trace.rows.iter().zip(&expected) {
                    assert_eq!(&r.payload, span);
                    assert_eq!(
                        &serde_json::to_vec(r.event.as_ref().unwrap()).unwrap(),
                        event
                    );
                }
                let mut raw = vec![];
                export(&trace, &mut raw, 2, &[]).unwrap();
                assert_eq!(raw, input);
            }
            total += 1;
        }
    }
    assert_eq!(total, 42);
    eprintln!(
        "SIM_REPLAY bytes={bytes} rows={rows} ns={}",
        elapsed.as_nanos()
    );
}
