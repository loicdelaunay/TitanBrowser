//! Messages DNS (RFC 1035), juste ce qu'il faut pour demander les adresses
//! d'un nom et lire la réponse.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub const A: u16 = 1;
pub const AAAA: u16 = 28;

/// Question pour `name` ; `None` si le nom ne peut pas s'écrire.
pub fn query(name: &str, kind: u16) -> Option<Vec<u8>> {
    // Numéro 0 : la réponse est la même pour tous, donc en cache chez le
    // fournisseur (RFC 8484).
    let mut out = vec![0, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    let name = name.trim_end_matches('.');
    if name.is_empty() || name.len() > 253 {
        return None;
    }
    for label in name.split('.') {
        if label.is_empty() || label.len() > 63 || !label.is_ascii() {
            return None;
        }
        out.push(label.len() as u8);
        out.extend(label.as_bytes());
    }
    out.push(0);
    out.extend(kind.to_be_bytes());
    out.extend(1u16.to_be_bytes());
    Some(out)
}

#[derive(Debug, Default, Eq, PartialEq)]
pub struct Answer {
    pub addresses: Vec<IpAddr>,
    /// Durée de vie la plus courte, en secondes.
    pub ttl: u32,
    /// Le nom n'existe pas.
    pub missing: bool,
}

/// Lit une réponse ; `None` si elle est mal formée ou signale une panne.
pub fn parse(message: &[u8]) -> Option<Answer> {
    let word = |at: usize| Some(u16::from_be_bytes([*message.get(at)?, *message.get(at + 1)?]));
    let flags = word(2)?;
    if flags & 0x8000 == 0 {
        return None;
    }
    match flags & 0xf {
        0 => {},
        3 => return Some(Answer { missing: true, ttl: 60, ..Answer::default() }),
        _ => return None,
    }
    let mut at = 12;
    for _ in 0..word(4)? {
        at = skip_name(message, at)? + 4;
    }
    let mut answer = Answer { ttl: u32::MAX, ..Answer::default() };
    for _ in 0..word(6)? {
        at = skip_name(message, at)?;
        let (kind, size) = (word(at)?, word(at + 8)? as usize);
        let ttl = u32::from(word(at + 4)?) << 16 | u32::from(word(at + 6)?);
        let data = message.get(at + 10..at + 10 + size)?;
        at += 10 + size;
        let address = match kind {
            A => IpAddr::V4(Ipv4Addr::from(<[u8; 4]>::try_from(data).ok()?)),
            AAAA => IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(data).ok()?)),
            // Alias (CNAME) et le reste : seule leur durée compte.
            _ => {
                answer.ttl = answer.ttl.min(ttl);
                continue;
            },
        };
        answer.ttl = answer.ttl.min(ttl);
        answer.addresses.push(address);
    }
    if answer.ttl == u32::MAX {
        answer.ttl = 60;
    }
    Some(answer)
}

/// Position après le nom qui commence à `at`.
fn skip_name(message: &[u8], mut at: usize) -> Option<usize> {
    loop {
        let length = *message.get(at)?;
        match length {
            0 => return Some(at + 1),
            // Renvoi vers un nom déjà écrit : deux octets, et c'est fini.
            0xc0..=0xff => return Some(at + 2),
            1..=63 => at += 1 + length as usize,
            _ => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_is_written() {
        let bytes = query("a.exemple.fr.", A).unwrap();
        assert_eq!(&bytes[12..], b"\x01a\x07exemple\x02fr\x00\x00\x01\x00\x01");
        assert!(query("", A).is_none() && query("a..fr", A).is_none() && query(&"a".repeat(64), A).is_none());
    }

    #[test]
    fn an_answer_is_read() {
        let mut bytes = query("exemple.fr", A).unwrap();
        bytes[2] = 0x81;
        bytes[3] = 0x80;
        bytes[7] = 2;
        // Un alias, puis une adresse ; les noms renvoient à la question.
        bytes.extend(b"\xc0\x0c\x00\x05\x00\x01\x00\x00\x00\x1e\x00\x04\x01b\xc0\x0c");
        bytes.extend(b"\xc0\x0c\x00\x01\x00\x01\x00\x00\x01\x2c\x00\x04\x01\x02\x03\x04");
        assert_eq!(parse(&bytes), Some(Answer { addresses: vec!["1.2.3.4".parse().unwrap()], ttl: 30, missing: false }));
        // Coupée n'importe où, elle est refusée sans rien casser.
        for end in 0..bytes.len() {
            assert_eq!(parse(&bytes[..end]), None, "{end}");
        }
        bytes[3] = 0x83;
        assert!(parse(&bytes).unwrap().missing);
        bytes[3] = 0x82;
        assert_eq!(parse(&bytes), None, "panne du serveur");
    }
}
