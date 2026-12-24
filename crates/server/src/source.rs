//! Where a request comes from, for the limit on started sign-ins.
//!
//! The server runs behind reverse proxies. The address of the peer that
//! connected is the client's only when nothing sits in between, so
//! `X-Forwarded-For` is read only when the peer is one of the configured
//! trusted proxies, and then only up to the first address that is not one:
//! whatever a client wrote before that is the client's own claim.

use std::net::{IpAddr, Ipv6Addr};

use axum::http::HeaderMap;

/// A network in CIDR notation, or a single address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cidr {
    network: IpAddr,
    bits: u8,
}

impl Cidr {
    /// `127.0.0.0/8`, `::1`, `fd00::/8`. A single address is its own network.
    pub fn parse(text: &str) -> Result<Self, String> {
        let bad =
            || format!("trusted_proxies: {text:?} is not an address or a network like 10.0.0.0/8");
        let (address, bits) = match text.split_once('/') {
            Some((address, bits)) => (address, Some(bits)),
            None => (text, None),
        };
        let network: IpAddr = address.trim().parse().map_err(|_| bad())?;
        let mapped = network.is_ipv6() && canonical(network).is_ipv4();
        let network = canonical(network);
        let longest = if network.is_ipv4() { 32 } else { 128 };
        let bits = match bits {
            Some(bits) => {
                let bits: u8 = bits.trim().parse().map_err(|_| bad())?;
                // `::ffff:10.0.0.0/104` names an IPv4 network.
                if mapped {
                    bits.checked_sub(96).ok_or_else(bad)?
                } else {
                    bits
                }
            }
            None => longest,
        };
        if bits > longest {
            return Err(bad());
        }
        Ok(Self { network, bits })
    }

    pub fn contains(&self, address: IpAddr) -> bool {
        match (self.network, canonical(address)) {
            (IpAddr::V4(network), IpAddr::V4(address)) => prefix_matches(
                u32::from(network).into(),
                u32::from(address).into(),
                self.bits,
                32,
            ),
            (IpAddr::V6(network), IpAddr::V6(address)) => {
                prefix_matches(network.into(), address.into(), self.bits, 128)
            }
            _ => false,
        }
    }
}

fn prefix_matches(network: u128, address: u128, bits: u8, width: u8) -> bool {
    if bits == 0 {
        return true;
    }
    let shift = u32::from(width - bits);
    (network >> shift) == (address >> shift)
}

/// An IPv4-mapped IPv6 address is the IPv4 address.
fn canonical(address: IpAddr) -> IpAddr {
    address.to_canonical()
}

/// The proxies that are trusted when none are configured: this machine.
pub fn default_trusted() -> Vec<Cidr> {
    ["127.0.0.0/8", "::1"]
        .into_iter()
        .map(|text| Cidr::parse(text).expect("the default networks are valid"))
        .collect()
}

/// The client's address: the peer's, or behind a trusted peer the right-most
/// `X-Forwarded-For` address that is not a trusted proxy itself. A header
/// that cannot be read is ignored: the peer's address stands.
pub fn client_ip(peer: IpAddr, headers: &HeaderMap, trusted: &[Cidr]) -> IpAddr {
    let is_trusted = |address: IpAddr| trusted.iter().any(|net| net.contains(address));
    let peer = canonical(peer);
    if !is_trusted(peer) {
        return peer;
    }
    let mut hops = Vec::new();
    for value in headers.get_all("x-forwarded-for") {
        let Ok(value) = value.to_str() else {
            return peer;
        };
        for part in value.split(',') {
            match part.trim().parse::<IpAddr>() {
                Ok(address) => hops.push(canonical(address)),
                Err(_) => return peer,
            }
        }
    }
    hops.into_iter()
        .rev()
        .find(|address| !is_trusted(*address))
        .unwrap_or(peer)
}

/// Whether a request that changes something comes from a page of this
/// server, so that a form on another site cannot send it for a person.
/// Browsers send `Sec-Fetch-Site` and `Origin`; a client that sends neither
/// is no browser with a page of ours open, and whatever else the request
/// has to carry (a token, a cookie) still decides.
pub fn same_origin(public_url: &str, headers: &HeaderMap) -> bool {
    match (headers.get("sec-fetch-site"), headers.get("origin")) {
        (Some(site), _) if site != "same-origin" => false,
        (_, Some(origin)) => url::Url::parse(public_url).is_ok_and(|own| {
            origin.to_str().ok() == Some(own.origin().ascii_serialization().as_str())
        }),
        _ => true,
    }
}

/// What one source is counted under: an IPv4 address as it is, an IPv6 one
/// by its /64, since a household or an attacker holds a whole /64 at least.
pub fn source_of(address: IpAddr) -> IpAddr {
    match canonical(address) {
        IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from(u128::from(v6) & (!0u128 << 64))),
        v4 => v4,
    }
}

/// The wider network a source belongs to: an IPv6 /48, the size a site is
/// given, or the IPv4 address itself.
pub fn network_of(address: IpAddr) -> IpAddr {
    match canonical(address) {
        IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from(u128::from(v6) & (!0u128 << 80))),
        v4 => v4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn headers(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", value.parse().unwrap());
        headers
    }

    #[test]
    fn only_our_own_pages_may_send_a_form() {
        let own = "https://familie.example.org";
        let with = |pairs: &[(&'static str, &'static str)]| {
            let mut map = HeaderMap::new();
            for (name, value) in pairs {
                map.insert(*name, value.parse().unwrap());
            }
            map
        };
        assert!(same_origin(own, &with(&[])));
        assert!(same_origin(
            own,
            &with(&[("sec-fetch-site", "same-origin")])
        ));
        assert!(same_origin(own, &with(&[("origin", own)])));
        assert!(!same_origin(
            own,
            &with(&[("sec-fetch-site", "cross-site")])
        ));
        assert!(!same_origin(own, &with(&[("sec-fetch-site", "same-site")])));
        assert!(!same_origin(
            own,
            &with(&[("origin", "https://evil.example")])
        ));
        assert!(!same_origin(own, &with(&[("origin", "null")])));
        assert!(!same_origin(
            own,
            &with(&[
                ("sec-fetch-site", "same-origin"),
                ("origin", "http://familie.example.org")
            ])
        ));
    }

    #[test]
    fn networks_contain_their_addresses() {
        let net = Cidr::parse("10.1.0.0/16").unwrap();
        assert!(net.contains(ip("10.1.200.3")));
        assert!(!net.contains(ip("10.2.0.1")));
        assert!(net.contains(ip("::ffff:10.1.0.9")));
        assert!(Cidr::parse("::1").unwrap().contains(ip("::1")));
        assert!(!Cidr::parse("::1").unwrap().contains(ip("::2")));
        assert!(Cidr::parse("fd00::/8").unwrap().contains(ip("fd12::1")));
        assert!(Cidr::parse("0.0.0.0/0").unwrap().contains(ip("8.8.8.8")));
        assert!(!Cidr::parse("127.0.0.1").unwrap().contains(ip("127.0.0.2")));
    }

    #[test]
    fn bad_networks_are_refused() {
        for text in [
            "",
            "nope",
            "10.0.0.0/33",
            "::/129",
            "10.0.0.0/x",
            "10.0.0.0/",
        ] {
            assert!(Cidr::parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn an_untrusted_peer_cannot_name_its_address() {
        let trusted = default_trusted();
        let peer = ip("203.0.113.9");
        assert_eq!(client_ip(peer, &headers("198.51.100.1"), &trusted), peer);
    }

    #[test]
    fn a_trusted_peer_passes_the_forwarded_address_on() {
        let trusted = default_trusted();
        let got = client_ip(ip("127.0.0.1"), &headers("198.51.100.1"), &trusted);
        assert_eq!(got, ip("198.51.100.1"));
        // No header: the proxy itself.
        assert_eq!(client_ip(ip("::1"), &HeaderMap::new(), &trusted), ip("::1"));
    }

    #[test]
    fn a_chain_of_proxies_is_read_from_the_right() {
        let trusted = vec![
            Cidr::parse("127.0.0.1").unwrap(),
            Cidr::parse("10.0.0.0/8").unwrap(),
        ];
        // The client forged the first address; the proxy at 10.0.0.2 saw
        // 198.51.100.1; 10.0.0.3 is another proxy of ours.
        let value = "6.6.6.6, 198.51.100.1, 10.0.0.3";
        assert_eq!(
            client_ip(ip("10.0.0.2"), &headers(value), &trusted),
            ip("198.51.100.1")
        );
        // All hops trusted: the peer.
        assert_eq!(
            client_ip(ip("10.0.0.2"), &headers("10.0.0.7"), &trusted),
            ip("10.0.0.2")
        );
    }

    #[test]
    fn several_header_lines_count_as_one_list() {
        let trusted = default_trusted();
        let mut map = HeaderMap::new();
        map.append("x-forwarded-for", "6.6.6.6".parse().unwrap());
        map.append("x-forwarded-for", "198.51.100.1".parse().unwrap());
        assert_eq!(
            client_ip(ip("127.0.0.1"), &map, &trusted),
            ip("198.51.100.1")
        );
    }

    #[test]
    fn a_bad_header_leaves_the_peer() {
        let trusted = default_trusted();
        for value in ["garbage", "198.51.100.1, ", "198.51.100.1:80", ""] {
            assert_eq!(
                client_ip(ip("127.0.0.1"), &headers(value), &trusted),
                ip("127.0.0.1"),
                "{value:?}"
            );
        }
    }

    #[test]
    fn ipv6_is_grouped_by_its_64_and_mapped_ipv4_is_ipv4() {
        assert_eq!(
            source_of(ip("2001:db8:1:2:aaaa:bbbb:cccc:dddd")),
            source_of(ip("2001:db8:1:2::1"))
        );
        assert_ne!(
            source_of(ip("2001:db8:1:2::1")),
            source_of(ip("2001:db8:1:3::1"))
        );
        assert_eq!(source_of(ip("::ffff:192.0.2.7")), ip("192.0.2.7"));
        assert_eq!(source_of(ip("192.0.2.7")), ip("192.0.2.7"));
    }
}
