//! Russian taxpayer identification number extraction and checksum validation.
//! This module is deliberately deterministic: AI may rank candidates later,
//! but it must not turn an invalid INN into a valid organization.
use std::collections::BTreeSet;

const LEGAL_WEIGHTS: [u32; 9] = [2, 4, 10, 3, 5, 9, 4, 6, 8];
const PERSON11_WEIGHTS: [u32; 10] = [7, 2, 4, 10, 3, 5, 9, 4, 6, 8];
const PERSON12_WEIGHTS: [u32; 11] = [3, 7, 2, 4, 10, 3, 5, 9, 4, 6, 8];

fn checksum(digits: &[u32], weights: &[u32]) -> u32 {
    digits.iter().zip(weights).map(|(d, w)| d * w).sum::<u32>() % 11 % 10
}

/// Verify ten-digit legal-entity or twelve-digit individual/sole-trader INN.
pub fn is_valid_inn(value: &str) -> bool {
    if !matches!(value.len(), 10 | 12) || !value.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let digits: Vec<u32> = value.bytes().map(|b| (b - b'0') as u32).collect();
    match digits.len() {
        10 => checksum(&digits[..9], &LEGAL_WEIGHTS) == digits[9],
        12 => checksum(&digits[..10], &PERSON11_WEIGHTS) == digits[10]
            && checksum(&digits[..11], &PERSON12_WEIGHTS) == digits[11],
        _ => false,
    }
}

/// Find validated candidates with digit boundaries, including formatted INNs
/// such as "77 123 456 78". Avoid joining digits over arbitrary prose.
#[cfg(test)]
pub fn find_inns(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = BTreeSet::new();
    for start in 0..chars.len() {
        if !chars[start].is_ascii_digit()
            || (start > 0 && chars[start - 1].is_ascii_alphanumeric())
        {
            continue;
        }
        let mut candidate = String::new();
        let mut end = start;
        let mut last_digit = start;
        while end < chars.len() && candidate.len() < 12 {
            let ch = chars[end];
            if ch.is_ascii_digit() {
                candidate.push(ch);
                last_digit = end;
            } else if (ch == ' ' || ch == '\u{00a0}' || ch == '-')
                && end > start && chars[end - 1].is_ascii_digit()
                && end + 1 < chars.len() && chars[end + 1].is_ascii_digit()
            {
                // A formatting separator is only valid between digits.
            } else {
                break;
            }
            end += 1;
            if matches!(candidate.len(), 10 | 12)
                && (end == chars.len()
                    || (!chars[end].is_ascii_alphanumeric()
                        && !(matches!(chars[end], ' ' | '\u{00a0}' | '-')
                            && end + 1 < chars.len() && chars[end + 1].is_ascii_digit())))
                && is_valid_inn(&candidate)
                && last_digit + 1 == end
            {
                found.insert(candidate.clone());
            }
        }
    }
    found.into_iter().collect()
}

/// Automatic CRM attribution needs an explicit INN label, not just a
/// checksum-valid substring of a telephone, account or product number.
pub fn find_labeled_inns(text: &str) -> Vec<String> {
    let lower = text.to_lowercase();
    let mut found = BTreeSet::new();
    for label in ["инн", "inn"] {
        for (start, _) in lower.match_indices(label) {
            if lower[..start].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_') { continue; }
            let rest = &lower[start + label.len()..];
            if rest.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_') { continue; }
            let rest = rest.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '=' | '№' | '|' ));
            let rest = if let Some(after) = rest.strip_prefix("/кпп") {
                after.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ':' | '=' | '|' ))
            } else { rest };
            let mut digits = String::new();
            let mut chars = rest.chars().peekable();
            while let Some(c) = chars.next() {
                if c.is_ascii_digit() { digits.push(c); }
                else if matches!(c, ' ' | '\u{00a0}') && !digits.is_empty() && chars.peek().is_some_and(|n| n.is_ascii_digit()) { }
                else {
                    if c.is_alphanumeric() || c == '-' { digits.clear(); }
                    break;
                }
                if digits.len() > 12 { break; }
            }
            if is_valid_inn(&digits) { found.insert(digits); }
        }
    }
    found.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_label_is_required_for_automatic_attribution() {
        assert!(is_valid_inn("9511106839"));
        assert!(find_labeled_inns("Тел. +7 951 110 68 39; товар 7707083893").is_empty());
        assert!(find_labeled_inns("ИНН: +7 951 110 68 39").is_empty());
        assert_eq!(find_labeled_inns("ИНН\t7707083893\nКПП 773601001"), vec!["7707083893"]);
        assert_eq!(find_labeled_inns("ИНН/КПП: 7707083893/773601001"), vec!["7707083893"]);
        assert_eq!(find_labeled_inns("ИНН\n770 708 38 93"), vec!["7707083893"]);
    }
    #[test]
    fn checks_legal_entity_and_individual_digits() {
        assert!(is_valid_inn("7707083893"));
        assert!(is_valid_inn("500100732259"));
        assert!(!is_valid_inn("7707083894"));
        assert!(!is_valid_inn("500100732258"));
        assert!(!is_valid_inn("77O7083893"));
        assert!(!is_valid_inn("123456789"));
    }
    #[test]
    fn finds_only_bounded_valid_candidates() {
        assert_eq!(find_inns("ИНН: 7707083893; ИНН 500100732259, ошибочный 7707083894"),
            vec!["500100732259".to_string(), "7707083893".to_string()]);
        assert!(find_inns("A7707083893 and 77070838930").is_empty());
        assert_eq!(find_inns("ИНН 770 708 38 93"), vec!["7707083893".to_string()]);
    }
}
