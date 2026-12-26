//! Sockets on `[::]` that take IPv4 peers as well.
//!
//! Whether `[::]` does so by itself is up to the system: most Unix systems say yes,
//! Windows says no. BDS and the client use one socket for both families, so this asks.

use std::net::SocketAddr;

use socket2::{Domain, Protocol, Socket, Type};

fn bound(address: SocketAddr, kind: Type, protocol: Protocol) -> std::io::Result<Socket> {
    let socket = Socket::new(Domain::for_address(address), kind, Some(protocol))?;
    if address.is_ipv6() && address.ip().is_unspecified() {
        socket.set_only_v6(false)?;
    }
    // As tokio does: a port whose last connections still wind down can be had again. On
    // Windows the option would let two servers share the port.
    #[cfg(unix)]
    if kind == Type::STREAM {
        socket.set_reuse_address(true)?;
    }
    socket.bind(&address.into())?;
    socket.set_nonblocking(true)?;
    Ok(socket)
}

#[cfg(feature = "endpoint")]
pub(crate) fn tcp(address: SocketAddr) -> std::io::Result<tokio::net::TcpListener> {
    let socket = bound(address, Type::STREAM, Protocol::TCP)?;
    socket.listen(1024)?;
    tokio::net::TcpListener::from_std(socket.into())
}

#[cfg(feature = "discovery")]
pub(crate) fn udp(address: SocketAddr) -> std::io::Result<tokio::net::UdpSocket> {
    let socket = bound(address, Type::DGRAM, Protocol::UDP)?;
    tokio::net::UdpSocket::from_std(socket.into())
}
