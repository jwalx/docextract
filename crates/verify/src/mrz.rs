//! Machine-readable zone (passport and visa) repair with ICAO 9303 check digits.
//!
//! OCR often confuses O and 0, I and 1, B and 8 in MRZ lines. Each position
//! of a TD3 (2 x 44) or TD2 (2 x 36) line has a fixed character class, and
//! the document number, dates and the whole line carry check digits, so most
//! confusions can be undone exactly.

const TO_LETTER: &[(char, char)] = &[
    ('0', 'O'),
    ('1', 'I'),
    ('2', 'Z'),
    ('5', 'S'),
    ('6', 'G'),
    ('8', 'B'),
];
const TO_DIGIT: &[(char, char)] = &[
    ('O', '0'),
    ('Q', '0'),
    ('D', '0'),
    ('I', '1'),
    ('L', '1'),
    ('Z', '2'),
    ('S', '5'),
    ('G', '6'),
    ('B', '8'),
];

fn value(c: char) -> u32 {
    match c {
        '0'..='9' => c as u32 - '0' as u32,
        'A'..='Z' => c as u32 - 'A' as u32 + 10,
        _ => 0,
    }
}

/// ICAO 9303 check digit (weights 7, 3, 1).
pub fn check_digit(s: &str) -> char {
    let sum: u32 = s
        .chars()
        .zip([7u32, 3, 1].iter().cycle())
        .map(|(c, w)| value(c) * w)
        .sum();
    char::from_digit(sum % 10, 10).unwrap_or('0')
}

fn letter(c: char) -> char {
    TO_LETTER.iter().find(|(d, _)| *d == c).map_or(c, |x| x.1)
}

fn digit(c: char) -> char {
    TO_DIGIT.iter().find(|(l, _)| *l == c).map_or(c, |x| x.1)
}

/// Does this look like an MRZ line (44 or 36 characters of A-Z, 0-9 and <)?
pub fn looks_like_mrz(s: &str) -> bool {
    let t: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    (t.len() == 44 || t.len() == 36)
        && t.matches('<').count() >= 2
        && t.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '<')
}

/// Picks letter/digit readings for `field` so that `check` holds; keeps the
/// text as read when it already holds or no reading does.
fn fix_with_check(field: &str, check: char) -> String {
    if check_digit(field) == check {
        return field.to_string();
    }
    let chars: Vec<char> = field.chars().collect();
    let ambiguous: Vec<usize> = (0..chars.len())
        .filter(|&i| letter(chars[i]) != chars[i] || digit(chars[i]) != chars[i])
        .take(10)
        .collect();
    for mask in 1u32..(1 << ambiguous.len()) {
        let mut c = chars.clone();
        for (bit, &i) in ambiguous.iter().enumerate() {
            if mask & (1 << bit) != 0 {
                c[i] = if chars[i].is_ascii_digit() {
                    letter(chars[i])
                } else {
                    digit(chars[i])
                };
            }
        }
        let s: String = c.iter().collect();
        if check_digit(&s) == check {
            return s;
        }
    }
    field.to_string()
}

/// Repairs one MRZ line. Returns the line unchanged when it is not one.
pub fn repair(line: &str) -> String {
    let t: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    if !looks_like_mrz(&t) {
        return line.to_string();
    }
    let mut c: Vec<char> = t.chars().collect();
    let first_line = matches!(c[0], 'P' | 'V' | 'A' | 'C' | 'I')
        && (c[1] == '<' || c[1].is_ascii_uppercase())
        && c[2..5].iter().any(|x| x.is_ascii_alphabetic())
        && t[5..].contains("<<");
    // Line 1: type, issuing state and names are letters or fillers.
    if first_line && !c[13..19].iter().all(|x| x.is_ascii_digit()) {
        for x in c.iter_mut() {
            *x = letter(*x);
        }
        return c.into_iter().collect();
    }
    // Line 2: number (0-8) and its check (9), nationality (10-12), birth
    // date (13-18) + check (19), sex (20), expiry (21-26) + check (27).
    for i in [9, 19, 27] {
        c[i] = digit(c[i]);
    }
    for x in &mut c[10..13] {
        *x = letter(*x);
    }
    for i in (13..19).chain(21..27) {
        c[i] = digit(c[i]);
    }
    if c[20] == '0' {
        c[20] = '<';
    }
    let number: String = c[0..9].iter().collect();
    let fixed = fix_with_check(&number, c[9]);
    for (i, ch) in fixed.chars().enumerate() {
        c[i] = ch;
    }
    c.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repairs_ocr_confusions() {
        assert_eq!(
            repair("P<UT0R0SSI<<0LIVIA<DEVI<<<<<<<<<<<<<<<<<<<<<"),
            "P<UTOROSSI<<OLIVIA<DEVI<<<<<<<<<<<<<<<<<<<<<"
        );
        assert_eq!(
            repair("HD95573038UT09002144<3509102<<<<<<<<<<<<<<04"),
            "HD95573038UTO9002144<3509102<<<<<<<<<<<<<<04"
        );
        // A leading B read as 8 is put back by the number's check digit.
        let good = "BD20527406UTO6912060M3006117<<<<<<<<<<<<<<06";
        assert_eq!(check_digit("BD2052740"), '6');
        assert_eq!(repair("8D20527406UT06912060M3006117<<<<<<<<<<<<<<06"), good);
        assert_eq!(repair(good), good);
        assert_eq!(repair("not an mrz line"), "not an mrz line");
    }
}
