//! Logical column widths, pointer displacement and bounded width interpolation.
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

/// A column's widths before the table's room is shared out.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Natural {
    /// What most rows need: a rare, much longer value is cut short.
    pub typical: f32,
    /// What every row needs, up to the column's limit.
    pub full: f32,
}

impl Natural {
    /// A column that takes one width whatever the room (a figure, or a
    /// width set by hand).
    pub fn fixed(width: f32) -> Self {
        Self {
            typical: width,
            full: width,
        }
    }
}

/// The widths of the columns for `room`: each column takes what most of its
/// rows need, and those with longer values share what room is left, each in
/// proportion to what it lacks, up to what every row needs. Widths are
/// whole pixels; their sum may fall short of the room, never beyond what
/// the columns need.
pub fn allocate(columns: &[Natural], room: f32) -> Vec<f32> {
    let base: f32 = columns.iter().map(|column| column.typical).sum();
    let wanted: f32 = columns
        .iter()
        .map(|column| (column.full - column.typical).max(0.))
        .sum();
    let share = if wanted > 0. {
        ((room - base).max(0.) / wanted).min(1.)
    } else {
        0.
    };
    columns
        .iter()
        .map(|column| {
            (column.typical + (column.full - column.typical).max(0.) * share)
                .floor()
                .max(column.typical)
        })
        .collect()
}

/// How a column of a resizable list takes part in sharing the
/// table's room (`fill`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Share {
    /// A width of its own: a column of a few labels, or one dragged to a width.
    Fixed(f32),
    /// Text: what most rows need, down to `min` while the last column would
    /// be narrower than its share of the room, up to what every row needs
    /// while the last column has more than its longest value needs. A
    /// width `set` by dragging gives way only when the last column would be
    /// narrower than its minimum.
    Text {
        natural: Natural,
        min: f32,
        set: bool,
    },
    /// The last column: the room the others leave, at least `min`. `full`
    /// is what its longest value needs.
    Fill { full: f32, min: f32 },
}

/// The share of the room a list's last column keeps before the text beside
/// it is cut short, unless its longest value needs less: reserve space for longer text.
const FILL_SHARE: f32 = 1. / 3.;

/// A list's widths for `room`, and how much wider each column can be
/// dragged: as far as the last column and the other text columns can give
/// way, so that the columns still span the room and nothing is pushed out
/// of the table.
///
/// The last column takes the room the others leave. When that is less than
/// its share of the room (`FILL_SHARE`), the text columns narrow toward
/// their minimums, each by its share of what they can give up; when it is
/// less than the last column's minimum, the widths set by dragging give way
/// too; past that the columns overflow the room. When the last column has
/// more than its longest value needs, the text columns widen toward what
/// all of their rows need, and the last column keeps the rest. Widths are
/// whole pixels.
pub fn fill(columns: &[Share], room: f32) -> (Vec<f32>, Vec<f32>) {
    let mut widths: Vec<f32> = columns
        .iter()
        .map(|column| match *column {
            Share::Fixed(width) => width,
            Share::Text { natural, .. } => natural.typical,
            Share::Fill { .. } => 0.,
        })
        .collect();
    let Some((last, full, minimum)) =
        columns
            .iter()
            .enumerate()
            .find_map(|(index, column)| match *column {
                Share::Fill { full, min } => Some((index, full, min)),
                _ => None,
            })
    else {
        return (
            widths.iter().map(|width| width.floor()).collect(),
            vec![0.; columns.len()],
        );
    };
    let texts = || {
        columns
            .iter()
            .enumerate()
            .filter_map(|(index, column)| match *column {
                Share::Text { natural, min, set } => Some((index, natural, min, set)),
                _ => None,
            })
    };
    // Narrows the text columns (those set by dragging only when `set`) for
    // the last column to have `target`, each by its share of what they can
    // give up.
    let narrow = |widths: &mut Vec<f32>, target: f32, set: bool| {
        let rest = room - widths.iter().sum::<f32>();
        let spare: f32 = texts()
            .filter(|column| set || !column.3)
            .map(|(index, _, min, _)| (widths[index] - min).max(0.))
            .sum();
        if rest < target && spare > 0. {
            let take = ((target - rest) / spare).min(1.);
            for (index, _, min, _) in texts().filter(|column| set || !column.3) {
                widths[index] -= (widths[index] - min).max(0.) * take;
            }
        }
    };
    let rest = room - widths.iter().sum::<f32>();
    if rest > full {
        let wanted: f32 = texts()
            .map(|(_, natural, _, _)| (natural.full - natural.typical).max(0.))
            .sum();
        if wanted > 0. {
            let share = ((rest - full) / wanted).min(1.);
            for (index, natural, _, _) in texts() {
                widths[index] = natural.typical + (natural.full - natural.typical).max(0.) * share;
            }
        }
    } else {
        narrow(
            &mut widths,
            (room * FILL_SHARE).min(full).max(minimum),
            false,
        );
        narrow(&mut widths, minimum, true);
    }
    for (index, width) in widths.iter_mut().enumerate() {
        if index != last {
            *width = width.floor();
        }
    }
    let others: f32 = widths.iter().sum();
    widths[last] = (room - others).floor().max(minimum);
    // What each column can be dragged wider by: the last column down to its
    // minimum, then the other text columns down to theirs.
    let yield_last = widths[last] - minimum;
    let yields: Vec<f32> = columns
        .iter()
        .zip(&widths)
        .map(|(column, width)| match *column {
            Share::Text { min, .. } => (width - min).max(0.),
            _ => 0.,
        })
        .collect();
    let total: f32 = yields.iter().sum();
    let reach = yields
        .iter()
        .enumerate()
        .map(|(index, own)| {
            if index == last {
                0.
            } else {
                yield_last + total - own
            }
        })
        .collect();
    (widths, reach)
}

/// A column header being dragged.
pub struct HeaderDrag<K> {
    pub key: K,
    /// The pointer's x when it took the header, and now.
    pub grab: f32,
    pub pointer: f32,
    /// Where the column started, and where each column is laid out now
    /// in logical coordinates.
    pub start: f32,
    pub places: HashMap<K, f32>,
    /// How far left and right the column can go: within the scrolled
    /// columns, after the fixed name.
    pub lo: f32,
    pub hi: f32,
}
impl<K> HeaderDrag<K> {
    /// Where the pointer has taken the column: its start moved as far as the
    /// pointer has. It decides the column's place, even past either end.
    pub fn reach(&self) -> f32 {
        self.start + self.pointer - self.grab
    }
    /// Where the column is drawn: where it reaches, within the scrolled columns.
    pub fn at(&self) -> f32 {
        self.reach().clamp(self.lo, self.hi.max(self.lo))
    }
}

/// A column easing from one width to another.
#[derive(Clone, Copy)]
pub struct WidthGlide {
    pub from: f32,
    pub to: f32,
    pub started: Instant,
}
impl WidthGlide {
    pub fn progress(&self, now: Instant, duration: Duration) -> f32 {
        if duration.is_zero() {
            return 1.;
        }
        now.saturating_duration_since(self.started).as_secs_f32() / duration.as_secs_f32()
    }
    pub fn at(&self, now: Instant, duration: Duration, ease: impl FnOnce(f32) -> f32) -> f32 {
        let progress = self.progress(now, duration);
        // The curve lands a hair off either end: its ends are taken exactly.
        if progress <= 0. {
            self.from
        } else if progress >= 1. {
            self.to
        } else {
            self.from + (self.to - self.from) * ease(progress)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_columns_share_the_room_left_up_to_what_they_need() {
        let columns = [
            Natural {
                typical: 200.,
                full: 300.,
            },
            Natural::fixed(64.),
            Natural {
                typical: 100.,
                full: 400.,
            },
        ];
        // No room to spare: what most rows need.
        assert_eq!(allocate(&columns, 300.), [200., 64., 100.]);
        // Room for half of what they lack, shared by how much each lacks.
        assert_eq!(allocate(&columns, 564.), [250., 64., 250.]);
        // More than enough: no wider than every row needs, the rest left empty.
        assert_eq!(allocate(&columns, 2000.), [300., 64., 400.]);
    }

    #[test]
    fn the_last_list_column_takes_the_room_the_others_leave() {
        let name = Share::Text {
            natural: Natural {
                typical: 240.,
                full: 320.,
            },
            min: 160.,
            set: false,
        };
        let key = Share::Text {
            natural: Natural {
                typical: 160.,
                full: 200.,
            },
            min: 100.,
            set: false,
        };
        let columns = [
            name,
            key,
            Share::Fixed(90.),
            Share::Fill {
                full: 900.,
                min: 240.,
            },
        ];
        // The others as most rows need them, the description the rest; it
        // can give way down to its minimum, the text columns to theirs.
        let (widths, reach) = fill(&columns, 1200.);
        assert_eq!(widths, [240., 160., 90., 710.]);
        assert_eq!(reach, [470. + 60., 470. + 80., 470. + 140., 0.]);
        // A column dragged narrower gives its room to the last column only.
        let dragged = [Share::Fixed(180.), key, Share::Fixed(90.), columns[3]];
        assert_eq!(fill(&dragged, 1200.).0, [180., 160., 90., 770.]);
        // Short of room: the text columns narrow, each by its share of what
        // it can give up, for the last column to keep its share of the
        // room, and to its minimum before the columns overflow.
        let wide = |typical: f32, min: f32| Share::Text {
            natural: Natural {
                typical,
                full: typical,
            },
            min,
            set: false,
        };
        let long = [
            wide(500., 160.),
            wide(300., 100.),
            Share::Fixed(90.),
            columns[3],
        ];
        assert_eq!(fill(&long, 1200.).0, [443., 266., 90., 401.]);
        let (widths, _) = fill(&columns, 640.);
        assert_eq!(widths, [188., 121., 90., 241.]);
        let (widths, _) = fill(&columns, 500.);
        assert_eq!(widths, [160., 100., 90., 240.]);
        // More than the last column needs: the text columns widen toward
        // what every row needs, the last column keeps the rest.
        let (widths, _) = fill(&columns, 1600.);
        assert_eq!(widths, [320., 200., 90., 990.]);
        let (widths, _) = fill(&columns, 1500.);
        assert_eq!(widths, [313., 196., 90., 901.]);
        // A width set by dragging gives way only for the last column's minimum.
        let set = Share::Text {
            natural: Natural::fixed(300.),
            min: 160.,
            set: true,
        };
        let columns = [set, key, Share::Fixed(90.), columns[3]];
        assert_eq!(fill(&columns, 800.).0, [300., 143., 90., 267.]);
        assert_eq!(fill(&columns, 700.).0, [270., 100., 90., 240.]);
    }

    #[test]
    fn dragging_clamps_the_display_without_losing_pointer_reach() {
        let mut drag = HeaderDrag {
            key: 0,
            grab: 40.,
            pointer: 10.,
            start: 35.,
            places: HashMap::new(),
            lo: 20.,
            hi: 80.,
        };
        assert_eq!((drag.reach(), drag.at()), (5., 20.));
        drag.pointer = 100.;
        assert_eq!((drag.reach(), drag.at()), (95., 80.));
        drag.hi = 10.;
        assert_eq!(drag.at(), 20.);
    }

    #[test]
    fn glide_uses_exact_endpoints_and_skips_easing_when_disabled() {
        let started = Instant::now();
        let glide = WidthGlide {
            from: 40.,
            to: 80.,
            started,
        };
        let span = Duration::from_millis(100);
        assert_eq!(glide.at(started, span, |_| unreachable!()), 40.);
        assert_eq!(glide.at(started + span / 2, span, |x| x * x), 50.);
        assert_eq!(glide.at(started + span, span, |_| unreachable!()), 80.);
        assert_eq!(glide.at(started, Duration::ZERO, |_| unreachable!()), 80.);
    }
}
