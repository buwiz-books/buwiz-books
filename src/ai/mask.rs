//! Masks long numbers in text for an AI provider.

const LONGEST_KEPT_RUN: usize = 9;

/// Replaces each run of ten or more digits with stars and its last four digits. One space or hyphen between two digits
/// belongs to the run.
pub fn long_numbers(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let is_digit = |index: usize| chars.get(index).is_some_and(char::is_ascii_digit);
    let mut masked = String::with_capacity(text.len());
    let mut start = 0;
    while start < chars.len() {
        if !is_digit(start) {
            masked.push(chars[start]);
            start += 1;
            continue;
        }
        let mut end = start + 1;
        while is_digit(end) || (matches!(chars.get(end), Some(' ' | '-')) && is_digit(end + 1)) {
            end += 1;
        }
        let run = &chars[start..end];
        let digits: Vec<char> = run.iter().copied().filter(char::is_ascii_digit).collect();
        if digits.len() > LONGEST_KEPT_RUN {
            masked.push_str("****");
            masked.extend(&digits[digits.len() - 4..]);
        } else {
            masked.extend(run);
        }
        start = end;
    }
    masked
}

#[cfg(test)]
mod tests {
    use super::long_numbers;

    #[test]
    fn long_numbers_keep_their_last_four_digits() {
        for (text, masked) in [
            ("CARD 4111111111111234 POS", "CARD ****1234 POS"),
            ("4111 1111 1111 1234", "****1234"),
            ("GCASH 09171234567", "GCASH ****4567"),
            ("to 1234-5678-9012, Peña", "to ****9012, Peña"),
            ("1234567890 and 0987654321", "****7890 and ****4321"),
        ] {
            assert_eq!(long_numbers(text), masked);
        }
    }

    #[test]
    fn numbers_that_one_space_or_hyphen_joins_are_one_run() {
        for (text, masked) in [
            ("POS 2026-12-25 1030 SM MAKATI", "POS ****1030 SM MAKATI"),
            ("INV 2026-001 1500.00", "INV ****1500.00"),
        ] {
            assert_eq!(long_numbers(text), masked);
        }
    }

    #[test]
    fn a_date_an_amount_or_a_short_number_alone_stays() {
        for text in [
            "2026-12-25",
            "1,234,567,890.12",
            "INV 123456789",
            "12345  67890",
            "12345--67890",
            "",
        ] {
            assert_eq!(long_numbers(text), text);
        }
    }
}
