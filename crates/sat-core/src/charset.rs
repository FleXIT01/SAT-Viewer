static ISO6937_HIGH: [&str; 96] = [
    "\u{a0}", "\u{a1}", "\u{a2}", "\u{a3}", "$", "\u{a5}", "#", "\u{a7}", "\u{a4}", "\u{2018}",
    "\u{201c}", "\u{ab}", "\u{2190}", "\u{2191}", "\u{2192}", "\u{2193}", "\u{b0}", "\u{b1}",
    "\u{b2}", "\u{b3}", "\u{d7}", "\u{b5}", "\u{b6}", "\u{b7}", "\u{f7}", "\u{2019}", "\u{201d}",
    "\u{bb}", "\u{bc}", "\u{bd}", "\u{be}", "\u{bf}", "", "\u{300}", "\u{301}", "\u{302}",
    "\u{303}", "\u{304}", "\u{306}", "\u{307}", "\u{308}", "", "\u{30a}", "\u{327}", "", "\u{30b}",
    "\u{328}", "\u{30c}", "\u{2014}", "\u{b9}", "\u{ae}", "\u{a9}", "\u{2122}", "\u{266a}",
    "\u{ac}", "\u{a6}", "", "", "", "", "", "", "", "", "\u{2126}", "\u{c6}", "\u{110}", "\u{a1}",
    "\u{126}", "", "\u{132}", "\u{13f}", "\u{141}", "\u{d8}", "\u{152}", "\u{ba}", "\u{131}", "",
    "\u{14a}", "\u{166}", "\u{127}", "\u{e6}", "\u{111}", "\u{f0}", "\u{127}", "\u{131}",
    "\u{133}", "\u{140}", "\u{142}", "\u{f8}", "\u{153}", "\u{df}", "\u{fe}", "\u{167}", "\u{14b}",
    "",
];

fn accent_for(byte: u8) -> Option<char> {
    match byte {
        0xC1..=0xC8 | 0xCA | 0xCB | 0xCD | 0xCE | 0xCF => {
            let index = (byte - 0xC1) as usize;
            ISO6937_ACCENTS.get(index).copied().flatten()
        }
        _ => None,
    }
}

const ISO6937_ACCENTS: [Option<char>; 15] = [
    Some('\u{300}'),
    Some('\u{301}'),
    Some('\u{302}'),
    Some('\u{303}'),
    Some('\u{304}'),
    Some('\u{306}'),
    Some('\u{307}'),
    Some('\u{308}'),
    None,
    Some('\u{30a}'),
    Some('\u{327}'),
    None,
    Some('\u{30b}'),
    Some('\u{328}'),
    Some('\u{30c}'),
];

fn compose(base: char, accent: char) -> Option<char> {
    match accent {
        '\u{300}' => match base {
            'a' => Some('à'),
            'e' => Some('è'),
            'i' => Some('ì'),
            'o' => Some('ò'),
            'u' => Some('ù'),
            'A' => Some('À'),
            'E' => Some('È'),
            'I' => Some('Ì'),
            'O' => Some('Ò'),
            'U' => Some('Ù'),
            _ => None,
        },
        '\u{301}' => match base {
            'a' => Some('á'),
            'e' => Some('é'),
            'i' => Some('í'),
            'o' => Some('ó'),
            'u' => Some('ú'),
            'y' => Some('ý'),
            'c' => Some('ć'),
            'n' => Some('ń'),
            's' => Some('ś'),
            'z' => Some('ź'),
            'A' => Some('Á'),
            'E' => Some('É'),
            'I' => Some('Í'),
            'O' => Some('Ó'),
            'U' => Some('Ú'),
            _ => None,
        },
        '\u{302}' => match base {
            'a' => Some('â'),
            'e' => Some('ê'),
            'i' => Some('î'),
            'o' => Some('ô'),
            'u' => Some('û'),
            'A' => Some('Â'),
            'E' => Some('Ê'),
            'I' => Some('Î'),
            'O' => Some('Ô'),
            'U' => Some('Û'),
            _ => None,
        },
        '\u{303}' => match base {
            'a' => Some('ã'),
            'n' => Some('ñ'),
            'o' => Some('õ'),
            'A' => Some('Ã'),
            'N' => Some('Ñ'),
            'O' => Some('Õ'),
            _ => None,
        },
        '\u{304}' => match base {
            'a' => Some('ā'),
            'e' => Some('ē'),
            'i' => Some('ī'),
            'o' => Some('ō'),
            'u' => Some('ū'),
            _ => None,
        },
        '\u{306}' => match base {
            'a' => Some('ă'),
            'g' => Some('ğ'),
            'u' => Some('ŭ'),
            _ => None,
        },
        '\u{307}' => match base {
            'c' => Some('ċ'),
            'e' => Some('ė'),
            'g' => Some('ġ'),
            'z' => Some('ż'),
            _ => None,
        },
        '\u{308}' => match base {
            'a' => Some('ä'),
            'e' => Some('ë'),
            'i' => Some('ï'),
            'o' => Some('ö'),
            'u' => Some('ü'),
            'y' => Some('ÿ'),
            'A' => Some('Ä'),
            'E' => Some('Ë'),
            'I' => Some('Ï'),
            'O' => Some('Ö'),
            'U' => Some('Ü'),
            _ => None,
        },
        '\u{30a}' => match base {
            'a' => Some('å'),
            'A' => Some('Å'),
            'u' => Some('ů'),
            _ => None,
        },
        '\u{327}' => match base {
            'c' => Some('ç'),
            's' => Some('ş'),
            'z' => Some('ż'),
            'C' => Some('Ç'),
            'S' => Some('Ş'),
            _ => None,
        },
        '\u{30b}' => match base {
            'o' => Some('ő'),
            'u' => Some('ű'),
            'O' => Some('Ő'),
            'U' => Some('Ű'),
            _ => None,
        },
        '\u{328}' => match base {
            'a' => Some('ą'),
            'e' => Some('ę'),
            'i' => Some('į'),
            'u' => Some('ų'),
            _ => None,
        },
        '\u{30c}' => match base {
            'c' => Some('č'),
            'd' => Some('ď'),
            'e' => Some('ě'),
            'n' => Some('ň'),
            'r' => Some('ř'),
            's' => Some('š'),
            't' => Some('ť'),
            'z' => Some('ž'),
            'C' => Some('Č'),
            'S' => Some('Š'),
            'Z' => Some('Ž'),
            _ => None,
        },
        _ => None,
    }
}

fn decode_iso6937(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    let mut pending: Option<char> = None;
    for byte in bytes {
        if *byte < 0x20 || *byte == 0x7F {
            pending = None;
            continue;
        }
        if let Some(accent) = accent_for(*byte) {
            pending = Some(accent);
            continue;
        }
        let base = if *byte < 0x80 {
            Some(*byte as char)
        } else if *byte >= 0xA0 {
            ISO6937_HIGH
                .get((*byte - 0xA0) as usize)
                .and_then(|s| s.chars().next())
        } else {
            None
        };
        match (pending.take(), base) {
            (Some(accent), Some(base)) => match compose(base, accent) {
                Some(combined) => out.push(combined),
                None => {
                    out.push(base);
                    out.push(accent);
                }
            },
            (Some(accent), None) => out.push(accent),
            (None, Some(base)) => out.push(base),
            (None, None) => {}
        }
    }
    if let Some(accent) = pending {
        out.push(accent);
    }
    out
}

fn decode_latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|b| *b as char).collect()
}

fn decode_utf16_be(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
        .collect();
    String::from_utf16_lossy(&units)
}

fn strip_utf16_padding(bytes: &[u8]) -> &[u8] {
    let mut end = bytes.len();
    while end >= 2 && bytes[end - 2] == 0x00 && bytes[end - 1] == 0x00 {
        end -= 2;
    }
    &bytes[..end]
}

/// Decodes DVB text and removes its control codes, such as emphasis marks.
pub fn decode(bytes: &[u8]) -> String {
    clean(&decode_table(bytes))
}

pub fn clean(text: &str) -> String {
    text.chars()
        .filter_map(|character| match character {
            '\u{8A}' | '\u{E08A}' | '\n' => Some('\n'),
            '\u{E080}'..='\u{E09F}' => None,
            other if other.is_control() => None,
            other => Some(other),
        })
        .collect()
}

fn decode_table(bytes: &[u8]) -> String {
    let Some((&first, rest)) = bytes.split_first() else {
        return String::new();
    };
    if first == 0x11 {
        return decode_utf16_be(strip_utf16_padding(rest));
    }
    let trimmed = match bytes.iter().position(|b| *b == 0x00 || *b == 0xFF) {
        Some(end) => &bytes[..end],
        None => bytes,
    };
    match first {
        0x01..=0x0B => decode_latin1(rest),
        0x10 if rest.len() >= 2 && rest[0] == 0x00 => decode_latin1(&rest[2..]),
        0x15 => String::from_utf8_lossy(rest).into_owned(),
        _ => decode_iso6937(trimmed),
    }
}

pub fn decode_or_empty(bytes: &[u8]) -> Option<String> {
    let decoded = decode(bytes);
    let trimmed = decoded.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_ascii_passes_through() {
        assert_eq!(decode(b"ORF 1"), "ORF 1");
        assert_eq!(decode(b""), "");
    }

    #[test]
    fn iso6937_combining_diaeresis_builds_umlauts() {
        assert_eq!(decode(&[0xC8, b'a']), "ä");
        assert_eq!(decode(&[0xC8, b'o']), "ö");
        assert_eq!(decode(&[0xC8, b'u']), "ü");
        assert_eq!(decode(&[0xC8, b'A']), "Ä");
        assert_eq!(decode(&[0xC8, b'O']), "Ö");
        assert_eq!(decode(&[0xC8, b'U']), "Ü");
    }

    #[test]
    fn iso6937_acute_and_grave_compose() {
        assert_eq!(decode(&[0xC2, b'e']), "é");
        assert_eq!(decode(&[0xC1, b'a']), "à");
        assert_eq!(decode(&[0xCF, b's']), "š");
    }

    #[test]
    fn iso6937_high_range_symbols() {
        assert_eq!(decode(&[0xB0]), "°");
        assert_eq!(decode(&[0xA9]), "\u{2018}");
        assert_eq!(decode(&[0xD3]), "©");
    }

    #[test]
    fn utf8_selector_is_honoured() {
        let mut bytes = vec![0x15];
        bytes.extend_from_slice("Österreich".as_bytes());
        assert_eq!(decode(&bytes), "Österreich");
    }

    #[test]
    fn utf16_selector_is_honoured() {
        let mut bytes = vec![0x11, 0x00, 0xD6];
        bytes.extend_from_slice(&[0x00, 0x73]);
        assert_eq!(decode(&bytes), "Ös");
    }

    #[test]
    fn latin1_selector_skips_control_byte() {
        assert_eq!(decode(&[0x05, 0xDC, b'b']), "Üb");
    }

    #[test]
    fn trailing_null_terminator_is_dropped() {
        assert_eq!(decode(b"ORF\x00junk"), "ORF");
    }
}
