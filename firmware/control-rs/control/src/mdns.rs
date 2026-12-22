//! Being found on the network: `wayzn-control.local` and the services Home Assistant looks for. A second board on the
//! same network calls itself `wayzn-control-2`.

use alloc::{format, string::String, vec};
use core::sync::atomic::Ordering::Relaxed;

use door_logic::mdns::{Host, Service, question, taken};
use embassy_net::{
    IpEndpoint, Ipv4Address, Stack,
    udp::{PacketMetadata, UdpSocket},
};
use embassy_time::{Duration, Instant, with_timeout};

use crate::shared::{log, net};

const NAME: &str = "wayzn-control";
const GROUP: Ipv4Address = Ipv4Address::new(224, 0, 0, 251);
const PORT: u16 = 5353;
/// Often enough that a router that forgets who listens is reminded, and for those who missed the first one.
const AGAIN: Duration = Duration::from_secs(60);

fn host(name: &str, address: [u8; 4]) -> Host {
    let service = |kind, port, txt| Service { kind, port, txt };
    let claimed = format!("claimed={}", net::CLAIMED.load(Relaxed) as u8);
    Host {
        name: name.into(),
        address,
        services: vec![
            service("_wayzn._tcp", 80, vec!["model=boardswap".into(), claimed]),
            service("_wayzn-brain._tcp", 80, vec![]),
            service("_telnet._tcp", 23, vec![]),
        ],
    }
}

/// The first name nobody else on the network has.
async fn free_name(socket: &UdpSocket<'_>, all: IpEndpoint, mine: [u8; 4], buf: &mut [u8]) -> String {
    for n in 1..10 {
        let name = if n == 1 { NAME.into() } else { format!("{NAME}-{n}") };
        let mut used = false;
        for _ in 0..3 {
            let _ = socket.send_to(&question(&name), all).await;
            let end = Instant::now() + Duration::from_millis(400);
            while let Ok(got) = with_timeout(end.saturating_duration_since(Instant::now()), socket.recv_from(buf)).await
            {
                used |= got.is_ok_and(|(n, _)| taken(&buf[..n], &name, mine));
            }
        }
        if !used {
            return name;
        }
    }
    format!("{NAME}-{}", mine[3])
}

#[embassy_executor::task]
pub async fn mdns(stack: Stack<'static>) {
    let (mut rx_meta, mut tx_meta) = ([PacketMetadata::EMPTY; 4], [PacketMetadata::EMPTY; 2]);
    let (mut rx, mut tx, mut buf) = (vec![0; 1500], vec![0; 1024], vec![0; 1500]);
    let mut socket = UdpSocket::new(stack, &mut rx_meta, &mut rx, &mut tx_meta, &mut tx);
    socket.set_hop_limit(Some(255));
    if socket.bind(PORT).is_err() || stack.join_multicast_group(GROUP).is_err() {
        log("mdns: not started: the door can only be found by its address".into());
        return;
    }
    let all = IpEndpoint::new(GROUP.into(), PORT);
    loop {
        stack.wait_config_up().await;
        let Some(config) = stack.config_v4() else { continue };
        let mine = config.address.address().octets();
        let name = free_name(&socket, all, mine, &mut buf).await;
        log(format!("mdns: {name}.local"));
        let mut announced: Option<Instant> = None;
        // A new address, or one lost: from the start.
        while stack.config_v4().is_some_and(|c| c.address.address().octets() == mine) {
            let host = host(&name, mine);
            if announced.is_none_or(|t| t.elapsed() > AGAIN) {
                announced = Some(Instant::now());
                let _ = socket.send_to(&host.announce(false), all).await;
            }
            let Ok(Ok((n, from))) = with_timeout(Duration::from_secs(2), socket.recv_from(&mut buf)).await else {
                continue;
            };
            if let Some(answer) = host.answer(&buf[..n], from.endpoint.port != PORT) {
                let to = if answer.direct { from.endpoint } else { all };
                let _ = socket.send_to(&answer.packet, to).await;
            }
        }
    }
}
