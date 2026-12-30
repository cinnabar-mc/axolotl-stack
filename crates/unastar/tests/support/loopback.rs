use std::net::{Ipv4Addr, SocketAddr, TcpListener, UdpSocket};

/// Picks a loopback port free for both HTTP signaling and the shared UDP socket.
pub fn address() -> SocketAddr {
    for _ in 0..32 {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        if UdpSocket::bind((Ipv4Addr::UNSPECIFIED, addr.port())).is_ok() {
            return addr;
        }
    }
    panic!("no free TCP and UDP port for NetherNet");
}
