//! How this device looks from outside: a router gives it another address, which the other side has to be
//! told. The relays of a call answer that question (STUN, RFC 8489), without a password.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

const COOKIE: [u8; 4] = [0x21, 0x12, 0xa4, 0x42];

/// "From where does this come?"
pub fn question(transaction: &[u8; 12]) -> [u8; 20] {
    let mut out = [0; 20];
    out[1] = 1; // A binding request with nothing in it.
    out[4..8].copy_from_slice(&COOKIE);
    out[8..].copy_from_slice(transaction);
    out
}

/// The address in the answer to [`question`]. `None` for anything else.
pub fn answer(datagram: &[u8], transaction: &[u8; 12]) -> Option<SocketAddr> {
    if datagram.get(..2)? != [1, 1] || datagram.get(4..8)? != COOKIE || datagram.get(8..20)? != transaction {
        return None;
    }
    let length = usize::from(u16::from_be_bytes([datagram[2], datagram[3]]));
    let mut rest = datagram.get(20..20 + length)?;
    while rest.len() >= 4 {
        let kind = u16::from_be_bytes([rest[0], rest[1]]);
        let length = usize::from(u16::from_be_bytes([rest[2], rest[3]]));
        let value = rest.get(4..4 + length)?;
        // XOR-MAPPED-ADDRESS: hidden from routers that rewrite addresses they see.
        if kind == 0x20 {
            return address(value, transaction);
        }
        rest = rest.get(4 + length.next_multiple_of(4)..).unwrap_or_default();
    }
    None
}

fn address(value: &[u8], transaction: &[u8; 12]) -> Option<SocketAddr> {
    let port = u16::from_be_bytes([value.get(2)? ^ COOKIE[0], value.get(3)? ^ COOKIE[1]]);
    let mut mask = [0; 16];
    mask[..4].copy_from_slice(&COOKIE);
    mask[4..].copy_from_slice(transaction);
    let bytes: Vec<u8> = value[4..].iter().zip(mask).map(|(byte, mask)| byte ^ mask).collect();
    let ip: IpAddr = match value[1] {
        1 => Ipv4Addr::from(<[u8; 4]>::try_from(bytes).ok()?).into(),
        2 => Ipv6Addr::from(<[u8; 16]>::try_from(bytes).ok()?).into(),
        _ => return None,
    };
    Some(SocketAddr::new(ip, port))
}

#[cfg(test)]
mod tests {
    use super::*;

    // RFC 5769, 2.2 and 2.3.
    const TRANSACTION: [u8; 12] = [0xb7, 0xe7, 0xa7, 0x01, 0xbc, 0x34, 0xd6, 0x86, 0xfa, 0x87, 0xdf, 0xae];

    fn said(attributes: &[u8]) -> Vec<u8> {
        let mut out = vec![1, 1, 0, attributes.len() as u8];
        out.extend(COOKIE);
        out.extend(TRANSACTION);
        out.extend(attributes);
        out
    }

    #[test]
    fn the_address_is_read_as_the_standard_writes_it() {
        let software = b"\x80\x22\x00\x0btest vector ";
        let four = [&software[..], &[0, 0x20, 0, 8, 0, 1, 0xa1, 0x47, 0xe1, 0x12, 0xa6, 0x43]].concat();
        assert_eq!(answer(&said(&four), &TRANSACTION), Some("192.0.2.1:32853".parse().unwrap()));
        let six = [
            0, 0x20, 0, 0x14, 0, 2, 0xa1, 0x47, 0x01, 0x13, 0xa9, 0xfa, 0xa5, 0xd3, 0xf1, 0x79, 0xbc, 0x25, 0xf4, 0xb5, 0xbe, 0xd2,
            0xb9, 0xd9,
        ];
        assert_eq!(answer(&said(&six), &TRANSACTION), Some("[2001:db8:1234:5678:11:2233:4455:6677]:32853".parse().unwrap()));
    }

    #[test]
    fn what_is_not_the_answer_is_none() {
        let whole = said(&[0, 0x20, 0, 8, 0, 1, 0xa1, 0x47, 0xe1, 0x12, 0xa6, 0x43]);
        for cut in 0..whole.len() {
            assert_eq!(answer(&whole[..cut], &TRANSACTION), None);
        }
        assert_eq!(answer(&whole, &[0; 12]), None, "to another question");
        assert_eq!(answer(&question(&TRANSACTION), &TRANSACTION), None, "a question");
        assert_eq!(answer(&said(&[0, 0x20, 0, 2, 0, 1, 0, 0]), &TRANSACTION), None, "a short address");
        assert_eq!(answer(&said(&[]), &TRANSACTION), None);
    }
}
