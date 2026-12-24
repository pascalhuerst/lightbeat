//! UDP sockets for multicast receiving.

use std::io;
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};
use std::time::Duration;

use socket2::{Domain, Protocol, Socket, Type};

/// `shared` lets several sockets (and other programs) take the same port,
/// which multicast receivers must allow for.
pub fn open(bind: SocketAddrV4, shared: bool, read_timeout: Duration) -> io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    if shared {
        socket.set_reuse_address(true)?;
        #[cfg(unix)]
        socket.set_reuse_port(true)?;
    }
    // Room for a scheduling hiccup; the system may give less.
    let _ = socket.set_recv_buffer_size(1 << 20);
    socket.bind(&bind.into())?;
    socket.set_read_timeout(Some(read_timeout))?;
    Ok(socket.into())
}

/// Joins the group on every local network, since nothing says which one the
/// audio is on. Leaving first makes the system report the membership anew,
/// which keeps switches that snoop IGMP from forgetting it.
pub fn join(socket: &UdpSocket, group: Ipv4Addr) -> io::Result<()> {
    let mut interfaces: Vec<Ipv4Addr> =
        crate::dmx_input::artnet::local_interfaces().iter().map(|i| i.ip).collect();
    if interfaces.is_empty() {
        interfaces.push(Ipv4Addr::UNSPECIFIED);
    }
    let mut result = Err(io::Error::other("no network"));
    for interface in interfaces {
        let _ = socket.leave_multicast_v4(&group, &interface);
        match socket.join_multicast_v4(&group, &interface) {
            Ok(()) => result = Ok(()),
            Err(e) if result.is_err() => result = Err(e),
            Err(_) => {}
        }
    }
    result
}
