//! A description that is one datagram. A machine with many addresses has more candidates
//! than fit, and most of them lead a neighbour nowhere.

use std::net::IpAddr;

use tracing::warn;

use super::packet::MAX_RELIABLE_TEXT;

/// Takes candidates out of the signal `text` until a reliable packet with it is one
/// datagram, first those least near `peer`; one always stays.
pub(super) fn to_one_datagram(text: &mut String, peer: IpAddr) {
    let peer = peer.to_canonical();
    while text.len() > MAX_RELIABLE_TEXT {
        let mut candidates = Vec::new();
        let mut at = 0;
        for line in text.split_inclusive('\n') {
            if let Some(candidate) = line.strip_prefix("a=candidate:") {
                candidates.push((nearness(candidate, peer), at..at + line.len()));
            }
            at += line.len();
        }
        // The last of those that are equally far: they are in the order of their priority.
        let farthest = candidates.iter().rev().min_by_key(|(near, _)| *near);
        match farthest {
            Some((_, line)) if candidates.len() > 1 => text.replace_range(line.clone(), ""),
            _ => {
                warn!(
                    len = text.len(),
                    "A LAN signal is too long for one datagram"
                );
                return;
            }
        }
    }
}

/// How much of its /24, or its /64, the address of a candidate shares with `peer`: 192 for
/// all of it, nothing if they cannot be compared.
fn nearness(candidate: &str, peer: IpAddr) -> Option<u32> {
    // `foundation component protocol priority address port ...`
    let address: IpAddr = candidate.split(' ').nth(4)?.parse().ok()?;
    match (address.to_canonical(), peer) {
        (IpAddr::V4(ours), IpAddr::V4(theirs)) => {
            let shared = (ours.to_bits() ^ theirs.to_bits()).leading_zeros();
            Some(shared.min(24) * 8)
        }
        (IpAddr::V6(ours), IpAddr::V6(theirs)) => {
            let shared = (ours.to_bits() ^ theirs.to_bits()).leading_zeros();
            Some(shared.min(64) * 3)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_candidates_near_the_peer_stay() {
        let candidate = |ip: &str| {
            format!("a=candidate:1 1 udp 2130706431 {ip} 19132 typ host generation 0\r\n")
        };
        let far: String = (0..12).map(|n| candidate(&format!("10.9.{n}.1"))).collect();
        let near = candidate("192.168.1.20");
        let six = candidate("2001:db8::1");
        let mut text = format!(
            "CONNECTRESPONSE 1 v=0\r\n{}{six}{far}{near}a=mid:0\r\n",
            "a=x\r\n".repeat(60)
        );
        let peer = "::ffff:192.168.1.3".parse().unwrap();
        assert!(text.len() > MAX_RELIABLE_TEXT);
        to_one_datagram(&mut text, peer);
        assert!(text.len() <= MAX_RELIABLE_TEXT);
        assert!(
            text.len() + near.len() > MAX_RELIABLE_TEXT,
            "no more than needed"
        );
        assert!(text.contains(&near) && !text.contains(&six));
        assert!(text.contains("10.9.0.1") && !text.contains("10.9.11.1"));
        assert!(text.starts_with("CONNECTRESPONSE 1 v=0\r\n") && text.ends_with("a=mid:0\r\n"));

        let mut alone = format!("CONNECTRESPONSE 1 {}{near}", "a=x\r\n".repeat(400));
        let before = alone.clone();
        to_one_datagram(&mut alone, peer);
        assert_eq!(alone, before, "one stays, whatever its length");
    }
}
