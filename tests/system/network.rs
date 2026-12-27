use hyunarium_system::network::{
    Connection, Exposure, TrafficSampler, is_ufw_enabled, parse_connections, parse_open_ports,
    parse_port_proxy,
};

#[test]
fn sorts_open_ports_by_who_can_reach_them() {
    let ports = parse_open_ports(
        "tcp LISTEN 0 128 127.0.0.1:3306 0.0.0.0:*\n\
         tcp LISTEN 0 128 0.0.0.0:27036 0.0.0.0:* users:((\"steam\",pid=52,fd=133))\n\
         tcp LISTEN 0 128 127.0.0.1:27036 0.0.0.0:* users:((\"steam\",pid=52,fd=134))\n\
         tcp LISTEN 0 128 [::]:27036 [::]:* users:((\"steam\",pid=52,fd=135))\n\
         tcp LISTEN 0 128 100.86.67.68%tailscale0:37471 0.0.0.0:*\n\
         udp UNCONN 0 0 0.0.0.0%lo:48642 0.0.0.0:*\n",
    );
    let summary: Vec<_> = ports.iter().map(|port| (port.number, port.exposure)).collect();
    assert_eq!(
        summary,
        [
            (27036, Exposure::Everyone),
            (37471, Exposure::PrivateNetwork),
            (3306, Exposure::ThisComputer),
            (48642, Exposure::ThisComputer),
        ]
    );
    assert_eq!((ports[0].program.as_deref(), ports[0].process_id), (Some("steam"), Some(52)));
}

#[test]
fn finds_the_container_behind_a_port() {
    let line = "/usr/bin/docker-proxy\0-proto\0tcp\0-host-ip\x000.0.0.0\0-host-port\x008080\0-container-ip\x00172.18.0.2\0-container-port\x0080\0";
    assert_eq!(parse_port_proxy(line), Some((("tcp".to_owned(), 8080), "172.18.0.2:80".to_owned())));
    assert_eq!(parse_port_proxy("/usr/bin/other\0-proto\0tcp"), None);
}

#[test]
fn turns_connection_counters_into_traffic() {
    let read = |received: u64| {
        parse_connections(&format!(
            "0 0 192.168.1.5:60810 162.159.130.234:443 users:((\"Discord\",pid=27,fd=21))\n\
             \t cubic bytes_sent:100 bytes_acked:101 bytes_received:{received} segs_out:4\n\
             0 0 127.0.0.1:5000 127.0.0.1:6000 users:((\"Discord\",pid=27,fd=22))\n\
             \t cubic bytes_sent:9 bytes_received:9\n"
        ))
    };
    let mut sampler = TrafficSampler::new();
    let first = sampler.record(read(1000), None);
    assert_eq!((first[0].total_received, first[0].connection_count), (0, 1));
    let second = sampler.record(read(3000), Some(2.0));
    assert_eq!(second[0].traffic.incoming, 1000.0);
    assert_eq!((second[0].total_received, second[0].total_sent), (2000, 0));

    // A connection opened in between counts from its start.
    let new = Connection {
        key: "a b".to_owned(),
        program: Some("curl".to_owned()),
        process_id: None,
        is_local: false,
        received: 500,
        sent: 0,
    };
    assert_eq!(sampler.record(vec![new], Some(1.0))[0].total_received, 500);
}

#[test]
fn reads_the_state_of_ufw() {
    assert!(is_ufw_enabled("# comment\nENABLED=yes\nLOGLEVEL=low\n"));
    assert!(!is_ufw_enabled("# ENABLED=yes\nENABLED=no\n"));
}
