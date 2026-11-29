//! A 5x7 dot-matrix font for words written by fireworks (and anything else made of dots):
//! A-Z, 0-9, some punctuation, a heart, and the letters Polish and Filipino words need
//! (Ą Ć Ę Ł Ń Ó Ś Ź Ż, Ñ). Lower case is drawn upper case. Glyph rows are 5-bit masks, top
//! row first; marks (accents, ogonek) sit on extra rows above/below the 7-row body.

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    None,
    Acute,
    Dot,
    Ogonek,
    Tilde,
}

const fn g(rows: [u8; 7]) -> ([u8; 7], Mark) {
    (rows, Mark::None)
}

fn base(c: char) -> Option<([u8; 7], Mark)> {
    Some(match c {
        'A' => g([0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001]),
        'B' => g([0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110]),
        'C' => g([0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110]),
        'D' => g([0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110]),
        'E' => g([0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111]),
        'F' => g([0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000]),
        'G' => g([0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111]),
        'H' => g([0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001]),
        'I' => g([0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110]),
        'J' => g([0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100]),
        'K' => g([0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001]),
        'L' => g([0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111]),
        'M' => g([0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001]),
        'N' => g([0b10001, 0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001]),
        'O' => g([0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110]),
        'P' => g([0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000]),
        'Q' => g([0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101]),
        'R' => g([0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001]),
        'S' => g([0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110]),
        'T' => g([0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100]),
        'U' => g([0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110]),
        'V' => g([0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100]),
        'W' => g([0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b10101, 0b01010]),
        'X' => g([0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001]),
        'Y' => g([0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100]),
        'Z' => g([0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111]),
        '0' => g([0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110]),
        '1' => g([0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110]),
        '2' => g([0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111]),
        '3' => g([0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110]),
        '4' => g([0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010]),
        '5' => g([0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110]),
        '6' => g([0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110]),
        '7' => g([0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000]),
        '8' => g([0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110]),
        '9' => g([0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100]),
        '!' => g([0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00000, 0b00100]),
        '?' => g([0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b00000, 0b00100]),
        '.' => g([0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100]),
        ',' => g([0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b00100, 0b01000]),
        '\'' => g([0b00100, 0b00100, 0b01000, 0b00000, 0b00000, 0b00000, 0b00000]),
        '-' => g([0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000]),
        '+' => g([0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000]),
        '&' => g([0b01100, 0b10010, 0b10100, 0b01000, 0b10101, 0b10010, 0b01101]),
        '♥' | '❤' => g([0b00000, 0b01010, 0b11111, 0b11111, 0b01110, 0b00100, 0b00000]),
        '*' | '★' => g([0b00100, 0b10101, 0b01110, 0b11111, 0b01110, 0b10101, 0b00100]),
        ' ' => g([0; 7]),
        'Ł' => g([0b10000, 0b10000, 0b10100, 0b11000, 0b10000, 0b10000, 0b11111]),
        'Ą' => (base('A')?.0, Mark::Ogonek),
        'Ę' => (base('E')?.0, Mark::Ogonek),
        'Ć' => (base('C')?.0, Mark::Acute),
        'Ń' => (base('N')?.0, Mark::Acute),
        'Ó' => (base('O')?.0, Mark::Acute),
        'Ś' => (base('S')?.0, Mark::Acute),
        'Ź' => (base('Z')?.0, Mark::Acute),
        'Ż' => (base('Z')?.0, Mark::Dot),
        'Ñ' => (base('N')?.0, Mark::Tilde),
        // a few accented letters friends may type: drawn with their mark
        'É' => (base('E')?.0, Mark::Acute),
        'Á' => (base('A')?.0, Mark::Acute),
        'Í' => (base('I')?.0, Mark::Acute),
        'Ú' => (base('U')?.0, Mark::Acute),
        _ => return None,
    })
}

/// Can this character be written (after upper-casing)?
pub fn supported(c: char) -> bool {
    c.to_uppercase().all(|u| base(u).is_some())
}

/// Keep only characters the font has (lower case is fine), collapse spaces, cut to `max`
pub fn sanitize(t: &str, max: usize) -> String {
    let mut out = String::new();
    for c in t.chars() {
        if c.is_whitespace() {
            if !out.ends_with(' ') && !out.is_empty() {
                out.push(' ');
            }
        } else if supported(c) {
            out.push(c);
        }
        if out.chars().count() >= max {
            break;
        }
    }
    out.trim().to_string()
}

/// Split into lines of at most `cols` characters at spaces (words longer than a line are cut)
pub fn lines(t: &str, cols: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in t.split(' ').filter(|w| !w.is_empty()) {
        let w: String = w.chars().take(cols).collect();
        match out.last_mut() {
            Some(l) if l.chars().count() + 1 + w.chars().count() <= cols => {
                l.push(' ');
                l.push_str(&w);
            }
            _ => out.push(w),
        }
    }
    out
}

/// Dot centres for `t` (upper-cased, wrapped at `cols`), centred on (0, 0), +y up, one unit
/// between neighbouring dots. Returns the dots and the (width, height) of the block.
pub fn layout(t: &str, cols: usize) -> (Vec<(f32, f32)>, (f32, f32)) {
    let ls = lines(&t.to_uppercase(), cols);
    let line_h = 11.0; // 2 mark rows + 7 body rows + 1 ogonek row + 1 gap
    let max_chars = ls.iter().map(|l| l.chars().count()).max().unwrap_or(0) as f32;
    let w = (max_chars * 6.0 - 1.0).max(0.0);
    let h = (ls.len() as f32 * line_h - 1.0).max(0.0);
    let mut dots = Vec::new();
    for (li, l) in ls.iter().enumerate() {
        let n = l.chars().count() as f32;
        let x0 = -(n * 6.0 - 1.0) * 0.5;
        // body row 0 of this line, from the top of the block
        let top = h * 0.5 - li as f32 * line_h - 2.0;
        for (ci, c) in l.chars().enumerate() {
            let Some((rows, mark)) = base(c) else { continue };
            let gx = x0 + ci as f32 * 6.0;
            for (r, bits) in rows.iter().enumerate() {
                for col in 0..5 {
                    if bits & (1 << (4 - col)) != 0 {
                        dots.push((gx + col as f32, top - r as f32));
                    }
                }
            }
            let mut put = |col: f32, row: f32| dots.push((gx + col, top - row));
            match mark {
                Mark::None => {}
                Mark::Acute => {
                    put(3.0, -2.0);
                    put(2.0, -1.0);
                }
                Mark::Dot => put(2.0, -1.5),
                Mark::Ogonek => {
                    put(3.0, 7.0);
                    put(4.0, 8.0);
                }
                Mark::Tilde => {
                    put(1.0, -1.5);
                    put(2.0, -2.0);
                    put(3.0, -1.5);
                    put(4.0, -2.0);
                }
            }
        }
    }
    (dots, (w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polish_and_filipino_words() {
        for w in ["TAK!", "Kocham cię", "Mahal kita", "Mabuhay!", "ŻÓŁĆ ĄĘŚŹŃ", "Señor ♥"] {
            assert!(w.chars().all(|c| c == ' ' || supported(c)), "{w}");
            let (dots, (wd, ht)) = layout(w, 14);
            assert!(!dots.is_empty() && wd > 0.0 && ht > 0.0);
            // centred
            let cx: f32 = dots.iter().map(|d| d.0).sum::<f32>() / dots.len() as f32;
            assert!(cx.abs() < wd * 0.25, "{w}: {cx}");
        }
    }

    #[test]
    fn sanitize_and_wrap() {
        assert_eq!(sanitize("  hi   there 😀 ", 14), "hi there");
        assert_eq!(sanitize("abcdefghijklmnopqrstuvwxyz", 14).chars().count(), 14);
        assert_eq!(lines("KOCHAM CIĘ BARDZO", 10), vec!["KOCHAM CIĘ", "BARDZO"]);
        assert_eq!(lines("ABCDEFGHIJKLMNOP", 6), vec!["ABCDEF"]);
    }
}
