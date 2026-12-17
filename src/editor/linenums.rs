//! Zeilennummern in Code- und Formelblöcken (rein, ohne GPUI): ganze Nummer oder Abstand
//! zur aktuellen Zeile (`editor.line_numbers`).

/// Wie die Nummern gezählt werden.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineNumbers {
    /// 1, 2, 3 …
    #[default]
    Absolute,
    /// Abstand zur aktuellen Zeile; die aktuelle Zeile zeigt ihre ganze Nummer.
    Relative,
}

impl LineNumbers {
    pub fn parse(s: &str) -> Self {
        match s {
            "relative" => LineNumbers::Relative,
            _ => LineNumbers::Absolute,
        }
    }

    /// Nummer der Zeile `index` (0-basiert) im Block; `current` ist die Zeile mit dem Cursor,
    /// wenn er im Block steht.
    pub fn label(self, index: usize, current: Option<usize>) -> usize {
        match (self, current) {
            (LineNumbers::Relative, Some(c)) if c != index => index.abs_diff(c),
            _ => index + 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(mode: LineNumbers, lines: usize, current: Option<usize>) -> Vec<usize> {
        (0..lines).map(|i| mode.label(i, current)).collect()
    }

    #[test]
    fn absolute_counts_from_one_wherever_the_caret_is() {
        assert_eq!(column(LineNumbers::Absolute, 4, Some(2)), [1, 2, 3, 4]);
        assert_eq!(column(LineNumbers::Absolute, 3, None), [1, 2, 3]);
    }

    #[test]
    fn relative_shows_the_distance_and_keeps_the_whole_number_on_the_current_line() {
        assert_eq!(column(LineNumbers::Relative, 5, Some(2)), [2, 1, 3, 1, 2]);
        assert_eq!(column(LineNumbers::Relative, 3, Some(0)), [1, 1, 2]);
    }

    #[test]
    fn relative_without_the_caret_in_the_block_falls_back_to_whole_numbers() {
        assert_eq!(column(LineNumbers::Relative, 3, None), [1, 2, 3]);
    }

    #[test]
    fn unknown_setting_values_mean_absolute() {
        assert_eq!(LineNumbers::parse("relative"), LineNumbers::Relative);
        assert_eq!(LineNumbers::parse("absolute"), LineNumbers::Absolute);
        assert_eq!(LineNumbers::parse("quatsch"), LineNumbers::Absolute);
    }
}
