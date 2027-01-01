//! Cyclic first-letter list navigation for type-ahead row jumps.

/// Fold a single navigation key, retaining letters with multi-character capitals.
pub fn initial_key(c: char) -> char {
    let mut upper = c.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some('İ'), None) => 'I',
        (Some(one), None) => one,
        _ => c,
    }
}

/// The place of the first of `initials` (each row's, `initial`) after
/// `selected` that is `typed`, going round to the top; from the top without
/// a selection. The selected row itself comes last: typing its letter again
/// where it is the only one keeps it.
pub fn next_match(
    initials: &[Option<char>],
    selected: Option<usize>,
    typed: char,
) -> Option<usize> {
    let typed = initial_key(typed);
    let count = initials.len();
    let start = selected.map_or(0, |index| index + 1);
    (0..count)
        .map(|step| (start + step) % count)
        .find(|&index| initials[index] == Some(typed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_keys_preserve_single_letter_matching() {
        let rows = [Some('Ж'), Some('Ü'), Some('I'), Some('ß')];
        for (i, key) in [(0, 'ж'), (1, 'ü'), (2, 'ı'), (2, 'İ'), (2, 'i'), (3, 'ß')] {
            assert_eq!(next_match(&rows, None, key), Some(i));
        }
    }

    #[test]
    fn a_letter_steps_through_its_rows_and_goes_round() {
        let rows = [Some('A'), Some('N'), Some('B'), Some('N'), None, Some('N')];
        assert_eq!(next_match(&rows, None, 'n'), Some(1));
        assert_eq!(next_match(&rows, Some(1), 'n'), Some(3));
        assert_eq!(next_match(&rows, Some(3), 'N'), Some(5));
        assert_eq!(next_match(&rows, Some(5), 'n'), Some(1));
        // From elsewhere, the next one after it.
        assert_eq!(next_match(&rows, Some(2), 'n'), Some(3));
        // The only one stays; none at all, nothing.
        assert_eq!(next_match(&rows, Some(0), 'a'), Some(0));
        assert_eq!(next_match(&rows, Some(0), 'z'), None);
        assert_eq!(next_match(&[], None, 'a'), None);
    }
}
