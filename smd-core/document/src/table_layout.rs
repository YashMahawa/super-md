//! One table column-width rule for every Reze reader (GTK, Windows, macOS,
//! Android), so a table balances the same way everywhere.
//!
//! Each app measures its columns in its own font (padding included) and
//! asks for widths. Short columns keep their words whole, prose wraps to a
//! few lines before anything squeezes further, the leftover room is shared
//! instead of going to the last column, and only a table whose columns
//! cannot fit even at their least width scrolls sideways.

/// One column as measured by the app, in the app's own units (px, dp…).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColumnMeasure {
    /// The longest piece that must not break: a word, or an inline code
    /// token (which the app may still break if it is longer than 14 em).
    pub longest_word: f32,
    /// The widest formula or picture in the column; these never shrink.
    pub widest_object: f32,
    /// The longest cell laid out on one line.
    pub one_line: f32,
}

/// Widths for `columns` in `room`, and whether the table must scroll
/// sideways because even the least widths do not fit. `em` is the font size.
pub fn table_column_widths(columns: &[ColumnMeasure], room: f32, em: f32) -> (Vec<f32>, bool) {
    if columns.is_empty() {
        return (Vec::new(), false);
    }
    let room = room.max(0.0);
    let least: Vec<f32> = columns
        .iter()
        .map(|c| c.widest_object.max(c.longest_word.clamp(4.0 * em, 14.0 * em)).min(c.one_line.max(c.widest_object)))
        .collect();
    let most: Vec<f32> = columns.iter().zip(&least).map(|(c, &l)| c.one_line.max(l)).collect();
    // About four lines of prose before a column squeezes further.
    let floor: Vec<f32> = most.iter().zip(&least).map(|(&m, &l)| (m / 4.0 + 2.0 * em).clamp(l, m)).collect();
    let preferred: Vec<f32> = most.iter().zip(&floor).map(|(&m, &f)| m.min(40.0 * em).max(f)).collect();
    let sum = |v: &[f32]| v.iter().sum::<f32>();

    let mut widths = if sum(&most) <= room {
        most.clone()
    } else if sum(&floor) <= room {
        let span = sum(&preferred) - sum(&floor);
        let r = if span > 0.0 { ((room - sum(&floor)) / span).min(1.0) } else { 1.0 };
        floor.iter().zip(&preferred).map(|(&f, &p)| f + (p - f) * r).collect()
    } else if sum(&least) <= room {
        let span = sum(&floor) - sum(&least);
        let r = if span > 0.0 { (room - sum(&least)) / span } else { 0.0 };
        least.iter().zip(&floor).map(|(&l, &f)| l + (f - l) * r).collect()
    } else {
        return (least, true);
    };
    // Room left after the preferred widths goes to the columns still short
    // of one line, in proportion to what they lack; then, when every column
    // is on one line, in proportion to its width (not all to the last).
    let mut left = room - sum(&widths);
    if left > 0.5 {
        let lack: Vec<f32> = widths.iter().zip(&most).map(|(&w, &m)| (m - w).max(0.0)).collect();
        let total = sum(&lack);
        if total > 0.0 {
            let give = left.min(total);
            for (w, l) in widths.iter_mut().zip(&lack) {
                *w += give * l / total;
            }
            left -= give;
        }
        let total = sum(&widths);
        if left > 0.5 && total > 0.0 {
            let scale = (total + left) / total;
            widths.iter_mut().for_each(|w| *w *= scale);
        }
    }
    (widths, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(word: f32, line: f32) -> ColumnMeasure {
        ColumnMeasure { longest_word: word, widest_object: 0.0, one_line: line }
    }

    #[test]
    fn a_table_that_fits_shares_the_spare_room_by_width() {
        let (w, scroll) = table_column_widths(&[column(40.0, 100.0), column(40.0, 300.0)], 800.0, 16.0);
        assert!(!scroll);
        assert!((w[0] - 200.0).abs() < 0.01 && (w[1] - 600.0).abs() < 0.01, "{w:?}");
    }

    #[test]
    fn portrait_phone_wraps_every_column_instead_of_squeezing_the_last() {
        // The DSA quiz table: two long code columns and one prose column, 360 dp wide.
        // Code tokens are measured at their break points (_ . / ( [ ,), as each app does.
        let cols = [column(90.0, 520.0), column(70.0, 300.0), column(60.0, 700.0)];
        let (w, scroll) = table_column_widths(&cols, 360.0, 16.0);
        assert!(!scroll, "{w:?}");
        assert!((w.iter().sum::<f32>() - 360.0).abs() < 0.5);
        // No column takes nearly everything, and the prose column keeps a usable width.
        assert!(w.iter().all(|&x| x >= 64.0 && x <= 200.0), "{w:?}");
    }

    #[test]
    fn long_tokens_are_capped_so_they_may_break() {
        let (w, scroll) = table_column_widths(&[column(900.0, 900.0), column(30.0, 60.0)], 400.0, 16.0);
        assert!(!scroll);
        assert!(w[0] <= 14.0 * 16.0 + 400.0 && w[1] >= 60.0 - 0.01, "{w:?}");
    }

    #[test]
    fn formulas_never_shrink_and_force_scrolling_when_too_wide() {
        let cols = [ColumnMeasure { longest_word: 20.0, widest_object: 500.0, one_line: 500.0 }, column(30.0, 200.0)];
        let (w, scroll) = table_column_widths(&cols, 400.0, 16.0);
        assert!(scroll);
        assert_eq!(w[0], 500.0);
    }
}
