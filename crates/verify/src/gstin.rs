//! Indian GST registration numbers: layout and check digit.
//!
//! `29ABCDE1234F1ZW` is state (2 digits), PAN (5 letters, 4 digits, a
//! letter), entity number, `Z` and a check character over the first 14. OCR
//! swaps of look-alike characters can be undone where the position allows
//! only a digit or only a letter, and the check character confirms the rest.

const ALPHABET: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
/// Digit and letter that OCR confuses.
const PAIRS: &[(char, char)] = &[
    ('0', 'O'),
    ('1', 'I'),
    ('2', 'Z'),
    ('5', 'S'),
    ('6', 'G'),
    ('8', 'B'),
];

/// The check character for the first 14 characters.
fn check_char(s: &[char]) -> Option<char> {
    let mut sum = 0;
    for (i, c) in s.iter().take(14).enumerate() {
        let p = c.to_digit(36)? * (1 + (i as u32 % 2));
        sum += p / 36 + p % 36;
    }
    Some(ALPHABET[((36 - sum % 36) % 36) as usize] as char)
}

fn valid(s: &[char]) -> bool {
    s.len() == 15 && check_char(s) == Some(s[14])
}

fn to_digit(c: char) -> char {
    match c {
        'Q' | 'D' => '0',
        'L' => '1',
        _ => PAIRS.iter().find(|p| p.1 == c).map_or(c, |p| p.0),
    }
}

fn to_letter(c: char) -> char {
    PAIRS.iter().find(|p| p.0 == c).map_or(c, |p| p.1)
}

fn swap(c: char) -> char {
    if c.is_ascii_digit() {
        to_letter(c)
    } else {
        to_digit(c)
    }
}

/// The number in capitals without spaces, look-alikes repaired when the check
/// character then holds, and whether it holds.
pub fn repair(s: &str) -> (String, bool) {
    let read: Vec<char> = s
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let as_read = || read.iter().collect::<String>();
    if read.len() != 15 || valid(&read) {
        return (as_read(), valid(&read));
    }
    let mut fixed = read.clone();
    for (i, c) in fixed.iter_mut().enumerate() {
        *c = match i {
            0 | 1 | 7..=10 => to_digit(*c),
            2..=6 | 11 | 13 => to_letter(*c),
            _ => *c,
        };
    }
    // The entity number and the check character may be either class: take a
    // swap only when exactly one makes the number valid.
    let mut options = vec![fixed.clone()];
    for i in [12, 14] {
        let mut o = fixed.clone();
        o[i] = swap(o[i]);
        options.push(o);
    }
    if valid(&options[0]) {
        return (options[0].iter().collect(), true);
    }
    let mut good: Vec<String> = options
        .iter()
        .filter(|o| valid(o))
        .map(|o| o.iter().collect())
        .collect();
    good.dedup();
    match good.as_slice() {
        [one] => (one.clone(), true),
        _ => (as_read(), false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 27ABCDE1234F1Z? is a made-up company.
    fn sample() -> String {
        let s: Vec<char> = "27ABCDE1234F1Z".chars().collect();
        format!("27ABCDE1234F1Z{}", check_char(&s).unwrap())
    }

    #[test]
    fn known_check_character() {
        assert!(repair(&sample()).1);
        let mut wrong = sample();
        wrong.replace_range(8..9, "9");
        assert!(!repair(&wrong).1);
    }

    #[test]
    fn look_alikes_are_repaired_and_spaces_dropped() {
        let good = sample();
        let mut bad = good.clone();
        bad.replace_range(3..4, "8"); // B read as 8
        assert_eq!(repair(&bad), (good.clone(), true));
        let spaced = format!("{} {}", &good[..2], &good[2..]).to_lowercase();
        assert_eq!(repair(&spaced), (good, true));
    }

    #[test]
    fn a_wrong_number_is_kept_as_read() {
        assert_eq!(repair("27ABC"), ("27ABC".into(), false));
    }
}
