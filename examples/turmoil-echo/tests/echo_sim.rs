use std::{net::Ipv4Addr, time::Duration};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use turmoil::net::{TcpListener, TcpStream};
use turmoil_echo::echo_line;

const PORT: u16 = 7_878;

fn echo_sim(seed: u64) -> turmoil::Builder {
    let mut builder = turmoil::Builder::new();
    let _configured = builder
        .simulation_duration(Duration::from_secs(30))
        .min_message_latency(Duration::from_millis(1))
        .max_message_latency(Duration::from_millis(50))
        .rng_seed(seed);
    builder
}

fn add_server(sim: &mut turmoil::Sim<'_>) {
    sim.host("server", || async {
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, PORT)).await?;
        let (stream, _peer) = listener.accept().await?;
        let _echoed = echo_line(stream).await?;
        Ok(())
    });
}

#[test]
fn echo_survives_seeded_latency() -> turmoil::Result {
    let mut sim = echo_sim(7).build();
    add_server(&mut sim);
    sim.client("client", async {
        let mut stream = TcpStream::connect(("server", PORT)).await?;
        stream.write_all(b"hello titania\n").await?;
        let mut reply = Vec::new();
        let _read = stream.read_to_end(&mut reply).await?;
        assert_eq!(reply, b"hello titania\n");
        Ok(())
    });
    sim.run()
}

#[test]
fn echo_is_deterministic_across_seeds() -> turmoil::Result {
    (0..16_u64).try_for_each(|seed| {
        let mut sim = echo_sim(seed).build();
        add_server(&mut sim);
        sim.client("client", async {
            let mut stream = TcpStream::connect(("server", PORT)).await?;
            stream.write_all(b"seeded\n").await?;
            let mut reply = Vec::new();
            let _read = stream.read_to_end(&mut reply).await?;
            assert_eq!(reply, b"seeded\n");
            Ok(())
        });
        sim.run()
    })
}

#[test]
fn partitioned_client_cannot_reach_server() -> turmoil::Result {
    let mut sim = echo_sim(11).build();
    add_server(&mut sim);
    sim.client("client", async {
        turmoil::partition("client", "server");
        let attempt = tokio::time::timeout(
            Duration::from_secs(2),
            TcpStream::connect(("server", PORT)),
        )
        .await;
        assert!(!matches!(attempt, Ok(Ok(_))), "partition must block the connection");
        turmoil::repair("client", "server");
        let mut stream = TcpStream::connect(("server", PORT)).await?;
        stream.write_all(b"healed\n").await?;
        let mut reply = Vec::new();
        let _read = stream.read_to_end(&mut reply).await?;
        assert_eq!(reply, b"healed\n");
        Ok(())
    });
    sim.run()
}
