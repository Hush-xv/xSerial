//! Filter channels, select a range and inspect raw samples without a window.
use argus_gpui_logic::{
    section_search::{card_matches, parse_query},
    selection::Picks,
    table_layout::{Natural, allocate},
    treemap::{Item, squarify},
    type_ahead::next_match,
    waveform::{measure, nearest},
};

fn main() {
    let names = ["Input A", "Input B", "Output"];
    let query = parse_query("audio input");
    let visible: Vec<_> = names
        .into_iter()
        .filter(|name| card_matches(&query, "Audio", &[name.to_string()]))
        .collect();
    assert_eq!(visible, ["Input A", "Input B"]);
    let mut picks = Picks::default();
    picks.select(Some(visible[0]));
    let next = next_match(&[Some('I'), Some('I')], Some(0), 'i').unwrap();
    picks.range(Some(visible[0]), &visible, visible[next], false);
    assert_eq!(picks.keys(), visible);
    let widths = allocate(
        &[
            Natural {
                typical: 80.,
                full: 160.,
            },
            Natural::fixed(48.),
        ],
        180.,
    );
    assert_eq!(widths, [132., 48.]);
    let items: Vec<_> = picks
        .keys()
        .iter()
        .zip([3., 1.])
        .map(|(key, weight)| Item {
            key: key.clone(),
            weight,
        })
        .collect();
    let layout = squarify(&items, 0.);
    assert!((layout[0].rect.area() - 0.75).abs() < 1e-9);
    let samples = [(0., Some(0.8)), (1., None), (2., Some(0.2))];
    assert_eq!(nearest(&samples, 1.5), None);
    let span = measure(&samples, 2., 0.).unwrap();
    assert_eq!((span.valid, span.missing), (2, 1));
    println!(
        "Selected {:?}, widths {widths:?}, range {span:?}",
        picks.keys()
    );
}
