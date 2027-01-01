use super::{Duration, EntityId, Instant, Kind, Model, Phase, Sample, Spring};

fn sample(generation: u64, phase: Phase) -> Sample {
    Sample {
        generation,
        phase,
        progress: None,
        count: 0,
        seconds: 0,
    }
}
fn put(m: &mut Model, port: u64, k: Kind, s: Sample, t: Instant) {
    m.observe(EntityId::from(port), || format!("VIRT{port}"), k, s, t);
}
#[test]
fn progress_preserves_id_and_switching_is_explicit() {
    let mut m = Model::default();
    let t = Instant::now();
    let s = sample(1, Phase::Running);
    put(&mut m, 1, Kind::Timer, s, t);
    put(&mut m, 2, Kind::File, s, t);
    let first = m.current(1.into(), t).unwrap().id;
    assert_eq!(first, m.items[0].id);
    m.cycle(first, true);
    put(
        &mut m,
        2,
        Kind::File,
        Sample {
            progress: Some(333),
            ..s
        },
        t + Duration::from_secs(2),
    );
    let a = m.current(1.into(), t).unwrap();
    assert_eq!(a.id, m.items[1].id);
    assert_eq!(a.started, t);
    assert_eq!(a.data.progress, Some(333));
    assert_eq!(m.items.len(), 2);
    m.trim(|v| v == EntityId::from(1));
    assert_eq!(m.pinned, None);
    assert_eq!(m.items.len(), 1);
}
#[test]
fn simultaneous_endings_keep_failure_and_return_to_pin() {
    let mut m = Model::default();
    let t = Instant::now();
    for k in [Kind::Record, Kind::File, Kind::Export] {
        put(&mut m, 1, k, sample(1, Phase::Running), t)
    }
    m.pinned = Some(m.items[0].id);
    put(&mut m, 1, Kind::File, sample(1, Phase::Failed), t);
    put(&mut m, 1, Kind::Export, sample(1, Phase::Done), t);
    let later = t + Duration::from_secs(10);
    assert_eq!(m.current(1.into(), later).unwrap().kind, Kind::File);
    assert_eq!(m.items[2].data.phase, Phase::Done);
    m.items[1].unread = false;
    assert_eq!(m.current(1.into(), later).unwrap().kind, Kind::Record);
}
#[test]
fn generation_replacement_never_fabricates_completion() {
    let mut m = Model::default();
    let t = Instant::now();
    put(&mut m, 1, Kind::Replay, sample(1, Phase::Running), t);
    let old = m.items[0].id;
    put(&mut m, 1, Kind::Replay, sample(2, Phase::Running), t);
    assert_eq!(m.items.len(), 1);
    assert_ne!(m.items[0].id, old);
}
#[test]
fn bounded_history_expires_without_removing_live_tasks() {
    let mut m = Model::default();
    let t = Instant::now();
    put(&mut m, 1, Kind::Record, sample(0, Phase::Running), t);
    for i in 1..500 {
        put(&mut m, 2, Kind::Timer, sample(i, Phase::Running), t);
        put(&mut m, 2, Kind::Timer, sample(i, Phase::Stopped), t);
        m.trim(|_| true);
    }
    assert_eq!(m.items.len(), 33);
    assert_eq!(m.current(1.into(), t).unwrap().kind, Kind::Timer);
    assert_eq!(
        m.current(1.into(), t + Duration::from_secs(1))
            .unwrap()
            .kind,
        Kind::Record
    );
}
#[test]
fn interruption_keeps_position_and_velocity() {
    let t = Instant::now();
    let mut s = Spring::default();
    s.advance(150., t, true);
    let at = t + Duration::from_millis(60);
    let x = s.advance(270., at, true);
    let v = s.v;
    assert!(x > 150. && x < 270. && v > 0.);
    assert_eq!(s.advance(180., at, true), x);
    assert_eq!(s.v, v);
    assert_eq!(s.advance(180., at + Duration::from_secs(1), true), 180.);
    assert_eq!(s.advance(300., at, false), 300.);
}
