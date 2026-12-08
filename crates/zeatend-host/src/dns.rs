//! The host's resolver configuration, and one DNS query over UDP that tells whether a name
//! exists (RFC 1035, section 4.1).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use tokio::net::UdpSocket;

/// The resolver configuration of the host.
pub const RESOLV_CONF: &str = "/etc/resolv.conf";

/// How long one name server has to answer.
const TIMEOUT: Duration = Duration::from_secs(2);

/// The name servers and search domains of a resolv.conf(5).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResolvConf {
    /// The `nameserver` addresses, in order.
    pub nameservers: Vec<IpAddr>,
    /// The domains of the last `search` line, as kubelet copies them into Pods: without a
    /// trailing dot, and without `.`.
    pub search: Vec<String>,
}

impl ResolvConf {
    /// Reads `text`. Without a `nameserver` line, the server is the local host (resolv.conf(5)).
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let mut conf = Self::default();
        for line in text.lines() {
            let mut words = line.split_whitespace();
            match words.next() {
                Some("nameserver") => conf
                    .nameservers
                    .extend(words.next().and_then(|a| a.parse::<IpAddr>().ok())),
                Some("search") => {
                    conf.search = words
                        .filter(|&d| d != ".")
                        .map(|d| d.trim_end_matches('.').to_owned())
                        .collect();
                }
                Some(_) | None => {}
            }
        }
        if conf.nameservers.is_empty() {
            conf.nameservers.push(IpAddr::V4(Ipv4Addr::LOCALHOST));
        }
        conf
    }
}

/// What a name server says about a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// NXDOMAIN: the name does not exist.
    NoName,
    /// NOERROR, with records or without (NODATA): the name exists.
    Exists,
    /// No server gave either answer.
    Failed(String),
}

/// The DNS port of `server`.
#[must_use]
pub const fn port_53(server: IpAddr) -> SocketAddr {
    SocketAddr::new(server, 53)
}

/// What the first of `servers` that answers says about `name`, an A query.
pub async fn ask(name: &str, servers: &[SocketAddr]) -> Answer {
    let mut answer = Answer::Failed("no name server".to_owned());
    for &server in servers {
        answer = ask_one(name, server).await;
        if !matches!(answer, Answer::Failed(_)) {
            break;
        }
    }
    answer
}

async fn ask_one(name: &str, server: SocketAddr) -> Answer {
    let mut id = [0_u8; 2];
    if aws_lc_rs::rand::fill(&mut id).is_err() {
        return Answer::Failed("the random number generator failed".to_owned());
    }
    let id = u16::from_be_bytes(id);
    let Some(query) = query(id, name) else {
        return Answer::Failed(format!("{name} is not a valid DNS name"));
    };
    let local: SocketAddr = match server {
        SocketAddr::V4(_) => (Ipv4Addr::UNSPECIFIED, 0).into(),
        SocketAddr::V6(_) => (Ipv6Addr::UNSPECIFIED, 0).into(),
    };
    let exchange = async {
        let socket = UdpSocket::bind(local).await?;
        socket.connect(server).await?;
        socket.send(&query).await?;
        let mut buf = [0_u8; 512];
        loop {
            let n = socket.recv(&mut buf).await?;
            if let Some(answer) = buf.get(..n).and_then(|r| answer(r, id)) {
                return Ok::<_, std::io::Error>(answer);
            }
        }
    };
    match tokio::time::timeout(TIMEOUT, exchange).await {
        Ok(Ok(answer)) => answer,
        Ok(Err(e)) => Answer::Failed(format!("{server}: {e}")),
        Err(_elapsed) => Answer::Failed(format!("{server}: no answer in {}s", TIMEOUT.as_secs())),
    }
}

/// A recursive A query for `name` with `id`; `None` when a label is longer than 63 octets or
/// the name longer than 255.
fn query(id: u16, name: &str) -> Option<Vec<u8>> {
    let mut q = Vec::with_capacity(18 + name.len());
    q.extend(id.to_be_bytes());
    // RD set, one question.
    q.extend([0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in name.split('.').filter(|l| !l.is_empty()) {
        q.push(u8::try_from(label.len()).ok().filter(|&n| n <= 63)?);
        q.extend(label.as_bytes());
    }
    q.push(0);
    let name_octets = q.len() - 12;
    // QTYPE A, QCLASS IN.
    q.extend([0, 1, 0, 1]);
    (name_octets <= 255).then_some(q)
}

/// The answer in `response` to the query `id`; `None` when it is not one.
fn answer(response: &[u8], id: u16) -> Option<Answer> {
    let [a, b, flags, codes, _, _, _, _, _, _, _, _, ..] = *response else {
        return None;
    };
    if u16::from_be_bytes([a, b]) != id || flags & 0x80 == 0 {
        return None;
    }
    Some(match codes & 0x0F {
        0 => Answer::Exists,
        3 => Answer::NoName,
        2 => Answer::Failed("SERVFAIL".to_owned()),
        5 => Answer::Failed("REFUSED".to_owned()),
        code => Answer::Failed(format!("response code {code}")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kubelet_takes_the_last_search_line() {
        let conf = ResolvConf::parse(
            "# search old.example\n\
             nameserver 127.0.0.53\n\
             nameserver fe80::1%eth0\n\
             search a.example\n\
             options edns0 trust-ad\n\
             search b.example. . c.example\n",
        );
        assert_eq!(conf.nameservers, [IpAddr::V4(Ipv4Addr::new(127, 0, 0, 53))]);
        assert_eq!(conf.search, ["b.example", "c.example"]);
        assert_eq!(
            ResolvConf::parse(""),
            ResolvConf {
                nameservers: vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
                search: vec![],
            }
        );
    }

    #[test]
    fn the_query_asks_for_the_a_record_of_the_name() {
        assert_eq!(
            query(0xABCD, "x.example.").unwrap(),
            [
                0xAB, 0xCD, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0, //
                1, b'x', 7, b'e', b'x', b'a', b'm', b'p', b'l', b'e', 0, //
                0, 1, 0, 1,
            ]
        );
        assert_eq!(query(1, &format!("{}.example", "a".repeat(64))), None);
        assert_eq!(query(1, &vec!["a".repeat(63); 4].join(".")), None);
    }

    /// A response header to the query 0xabcd with `rcode` and `answers` records.
    fn response(rcode: u8, answers: u8) -> Vec<u8> {
        vec![0xAB, 0xCD, 0x81, 0x80 | rcode, 0, 1, 0, answers, 0, 0, 0, 0]
    }

    #[test]
    fn nxdomain_says_the_name_does_not_exist_and_nodata_that_it_does() {
        assert_eq!(answer(&response(3, 0), 0xABCD), Some(Answer::NoName));
        assert_eq!(answer(&response(0, 0), 0xABCD), Some(Answer::Exists));
        assert_eq!(answer(&response(0, 1), 0xABCD), Some(Answer::Exists));
        assert_eq!(
            answer(&response(2, 0), 0xABCD),
            Some(Answer::Failed("SERVFAIL".to_owned()))
        );
        assert_eq!(answer(&response(3, 0), 0x1234), None);
        assert_eq!(answer(&response(3, 0)[..11], 0xABCD), None);
        let mut query = response(3, 0);
        query[2] = 0x01;
        assert_eq!(answer(&query, 0xABCD), None);
    }

    /// A name server on the loopback that answers NOERROR without records (NODATA) for names
    /// under `nodata.example`, and NXDOMAIN for the rest.
    async fn server() -> SocketAddr {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let addr = socket.local_addr().unwrap();
        tokio::spawn(async move {
            let mut buf = [0_u8; 512];
            while let Ok((n, from)) = socket.recv_from(&mut buf).await {
                let mut reply = buf[..n].to_vec();
                let label = b"\x06nodata";
                let nodata = reply.windows(label.len()).any(|w| w == label);
                reply[2] = 0x81;
                reply[3] = if nodata { 0x80 } else { 0x83 };
                socket.send_to(&reply, from).await.unwrap();
            }
        });
        addr
    }

    #[tokio::test]
    async fn a_name_server_tells_nxdomain_from_nodata() {
        let servers = [server().await];
        assert_eq!(ask("zeatend-1.ok.example", &servers).await, Answer::NoName);
        assert_eq!(
            ask("zeatend-1.nodata.example", &servers).await,
            Answer::Exists
        );
        let silent = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let both = [silent.local_addr().unwrap(), servers[0]];
        assert_eq!(ask("zeatend-1.ok.example", &both).await, Answer::NoName);
    }
}
