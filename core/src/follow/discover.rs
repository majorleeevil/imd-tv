//! TV boxes on the home network, found by the service they advertise.
use crate::follow::protocol::{SERVICE, advertised_box};
use mdns_sd::{ServiceDaemon, ServiceEvent};
use std::{net::IpAddr, time::{Duration, Instant}};

#[derive(Clone, Debug, PartialEq)]
pub struct FoundBox { pub name: String, pub host: String, pub port: u16 }

fn found(fullname: &str, addresses: impl IntoIterator<Item = IpAddr>, port: u16) -> Option<FoundBox> {
    let service = fullname.strip_suffix(&format!(".{SERVICE}.local."))?;
    // IPv4 first; a link-local IPv6 address can't be used without its interface.
    let host = addresses.into_iter().filter(|a| !matches!(a, IpAddr::V6(i) if i.is_unicast_link_local())).min_by_key(|a| (a.is_ipv6(), *a))?;
    Some(FoundBox { name: advertised_box(service).into(), host: host.to_string(), port })
}

/// Listens until the time is up or `enough` says so. No network, no boxes.
fn browse(for_how_long: Duration, enough: impl Fn(&FoundBox) -> bool) -> Vec<FoundBox> {
    let mut out: Vec<(String, FoundBox)> = Vec::new(); // by full name, to take out one that leaves
    let mut listen = |daemon: &ServiceDaemon| {
        let events = daemon.browse(&format!("{SERVICE}.local."))?;
        let until = Instant::now() + for_how_long;
        while let Ok(e) = events.recv_deadline(until) {
            match e {
                ServiceEvent::ServiceResolved(s) => {
                    let Some(b) = found(s.get_fullname(), s.get_addresses().iter().map(|a| a.to_ip_addr()), s.get_port()) else { continue };
                    let done = enough(&b);
                    out.retain(|(_, o)| o.name != b.name);
                    out.push((s.get_fullname().into(), b));
                    if done { break; }
                }
                ServiceEvent::ServiceRemoved(_, gone) => out.retain(|(n, _)| *n != gone),
                _ => {}
            }
        }
        Ok::<_, mdns_sd::Error>(())
    };
    match ServiceDaemon::new() {
        Ok(d) => { if let Err(e) = listen(&d) { log::warn!("TV boxes not looked for: {e}"); } let _ = d.shutdown(); }
        Err(e) => log::warn!("TV boxes not looked for: {e}"),
    }
    out.into_iter().map(|(_, b)| b).collect()
}

/// The boxes advertising now.
pub fn boxes(for_how_long: Duration) -> Vec<FoundBox> { browse(for_how_long, |_| false) }

/// The box of this name, as soon as it answers.
pub(crate) fn find(name: &str, within: Duration) -> Option<FoundBox> { browse(within, |b| b.name == name).into_iter().find(|b| b.name == name) }

#[cfg(test)]
mod tests {
    use super::*;
    // Nothing is sent: discovery itself isn't tried against a network.
    #[test] fn an_advertised_service_is_a_box() {
        let ips = |l: &[&str]| l.iter().map(|s| s.parse::<IpAddr>().unwrap()).collect::<Vec<_>>();
        let b = found("Lounge (IMD TV) (2)._imdtv-sync._tcp.local.", ips(&["fe80::1", "192.168.1.9"]), 41234).unwrap();
        assert_eq!(b, FoundBox { name: "Lounge".into(), host: "192.168.1.9".into(), port: 41234 });
        assert_eq!(found("Den._imdtv-sync._tcp.local.", ips(&["2001:db8::5"]), 1).unwrap().host, "2001:db8::5");
        assert_eq!(found("Den._imdtv-sync._tcp.local.", ips(&["fe80::1"]), 1), None);
        assert_eq!(found("Den._imdtv-sync._tcp.local.", ips(&[]), 1), None);
    }
}
