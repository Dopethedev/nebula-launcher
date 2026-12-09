use super::*;
use iroh::RelayMode;

fn minecraft_login(username: &str) -> Vec<u8> {
    let mut handshake = vec![0, 0xff, 0x05, 9];
    handshake.extend(b"localhost");
    handshake.extend([0x63, 0xdd, 2]);
    let mut login = vec![0, username.len().try_into().expect("test username length")];
    login.extend(username.bytes());
    login.extend([0; 16]);
    let mut encoded = vec![handshake.len().try_into().expect("test handshake length")];
    encoded.extend(handshake);
    encoded.push(login.len().try_into().expect("test login length"));
    encoded.extend(login);
    encoded
}

#[tokio::test]
async fn offline_invite_only_forwards_the_invited_username_and_revokes() -> Result<()> {
    timeout(Duration::from_secs(12), async {
        let backend = TcpListener::bind((LOOPBACK, 0)).await?;
        let expected = minecraft_login("OfflineGuest");
        let expected_backend = expected.clone();
        let address = backend.local_addr()?;
        let fake_game = tokio::spawn(async move {
            while let Ok((mut socket, _)) = backend.accept().await {
                let mut data = vec![0; expected_backend.len()];
                // Nebula's periodic world checks open and close a socket without a login.
                if socket.read_exact(&mut data).await.is_ok() {
                    assert_eq!(data, expected_backend);
                    socket.write_all(b"joined").await?;
                    socket.shutdown().await?;
                    return Ok::<_, std::io::Error>(());
                }
            }
            unreachable!("fake server closed")
        });

        let endpoint = Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Disabled)
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await?;
        let port = endpoint
            .bound_sockets()
            .into_iter()
            .find(SocketAddr::is_ipv4)
            .context("test host has no IPv4 socket")?
            .port();
        let host = Host::with_endpoint(endpoint, address);
        let mut invite = Invite::parse(&host.make_invite("OfflineGuest")?)?;
        invite.host = EndpointAddr::new(invite.host.id).with_ip_addr((LOOPBACK, port).into());

        let endpoint = Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Disabled)
            .bind()
            .await?;
        let fresh_invite = Invite::parse(&invite.encode()?)?;
        let guest = Guest::with_endpoint(endpoint, invite).await?;

        let mut wrong_name = TcpStream::connect(guest.address()).await?;
        wrong_name
            .write_all(&minecraft_login("OtherProfile"))
            .await?;
        wrong_name.shutdown().await?;
        assert_rejected(wrong_name)
            .await
            .context("wrong username")?;

        let mut invited = TcpStream::connect(guest.address()).await?;
        invited.write_all(&expected).await?;
        invited.shutdown().await?;
        let mut reply = Vec::new();
        invited
            .read_to_end(&mut reply)
            .await
            .context("valid offline guest")?;
        assert_eq!(reply, b"joined");
        fake_game.await??;

        host.revoke("OfflineGuest");
        let mut stale = TcpStream::connect(guest.address()).await?;
        stale.write_all(&expected).await?;
        stale.shutdown().await?;
        assert_rejected(stale).await.context("revoked invite")?;

        let endpoint = Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Disabled)
            .bind()
            .await?;
        let error = Guest::with_endpoint(endpoint, fresh_invite)
            .await
            .err()
            .context("a fresh connection accepted a revoked invite")?;
        assert_eq!(
            error.to_string(),
            "This invite is no longer valid or the host's world is closed. Ask the host for a new code."
        );

        Ok(())
    })
    .await?
}

async fn assert_rejected(mut game: TcpStream) -> Result<()> {
    let mut reply = Vec::new();
    if let Err(error) = game.read_to_end(&mut reply).await {
        ensure!(
            error.kind() == std::io::ErrorKind::ConnectionReset,
            "unexpected socket error: {error}"
        );
    }
    assert!(reply.is_empty());
    Ok(())
}

#[tokio::test]
async fn host_controls_track_lock_and_kick_active_guests() -> Result<()> {
    timeout(Duration::from_secs(12), async {
        let backend = TcpListener::bind((LOOPBACK, 0)).await?;
        let address = backend.local_addr()?;
        let _keep_backend_alive =
            tokio::spawn(async move { while let Ok((_socket, _)) = backend.accept().await {} });

        let endpoint = Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Disabled)
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await?;
        let port = endpoint
            .bound_sockets()
            .into_iter()
            .find(SocketAddr::is_ipv4)
            .context("test host has no IPv4 socket")?
            .port();
        let host = Host::with_endpoint(endpoint, address);

        let mut invite1 = Invite::parse(&host.make_invite("PlayerOne")?)?;
        invite1.host = EndpointAddr::new(invite1.host.id).with_ip_addr((LOOPBACK, port).into());
        let mut invite2 = Invite::parse(&host.make_invite("PlayerTwo")?)?;
        invite2.host = EndpointAddr::new(invite2.host.id).with_ip_addr((LOOPBACK, port).into());
        assert_eq!(
            host.invited_usernames(),
            vec!["PlayerOne".to_owned(), "PlayerTwo".to_owned()]
        );

        let ep1 = Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Disabled)
            .bind()
            .await?;
        let guest1 = Guest::with_endpoint(ep1, invite1).await?;

        // Give accept_guests a moment to register the connected guest.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let guests = host.connected_guests();
        assert_eq!(guests.len(), 1);
        assert_eq!(guests[0].username, "PlayerOne");

        // Locking prevents new guests while keeping PlayerOne connected.
        host.set_locked(true);
        assert!(host.is_locked());
        let ep2 = Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Disabled)
            .bind()
            .await?;
        assert!(Guest::with_endpoint(ep2, invite2).await.is_err());
        assert!(!guest1.is_closed());

        // Kicking PlayerOne closes their tunnel and revokes their invite.
        assert_eq!(host.kick("playerone"), 1);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(guest1.is_closed());
        assert_eq!(host.connected_count(), 0);
        assert_eq!(host.invited_usernames(), vec!["PlayerTwo".to_owned()]);

        Ok(())
    })
    .await?
}

#[tokio::test]
async fn world_transport_config_binds_and_bridges_large_chunk_bursts() -> Result<()> {
    timeout(Duration::from_secs(12), async {
        let backend = TcpListener::bind((LOOPBACK, 0)).await?;
        let address = backend.local_addr()?;
        let expected_login = minecraft_login("ChunkRunner");
        let burst: Vec<u8> = (0..(192 * 1024)).map(|i| (i % 251) as u8).collect();
        let expected_burst = burst.clone();

        let fake_server = tokio::spawn(async move {
            while let Ok((mut socket, _)) = backend.accept().await {
                let mut login = vec![0; expected_login.len()];
                if socket.read_exact(&mut login).await.is_ok() {
                    let mut received = vec![0; expected_burst.len()];
                    socket.read_exact(&mut received).await?;
                    assert_eq!(received, expected_burst);
                    socket.write_all(&expected_burst).await?;
                    socket.shutdown().await?;
                    return Ok::<_, std::io::Error>(());
                }
            }
            unreachable!("fake server closed")
        });

        let host_ep = Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Disabled)
            .alpns(vec![ALPN.to_vec()])
            .transport_config(world_transport_config())
            .bind()
            .await?;
        let port = host_ep
            .bound_sockets()
            .into_iter()
            .find(SocketAddr::is_ipv4)
            .context("test host has no IPv4 socket")?
            .port();
        let host = Host::with_endpoint(host_ep, address);
        let mut invite = Invite::parse(&host.make_invite("ChunkRunner")?)?;
        invite.host = EndpointAddr::new(invite.host.id).with_ip_addr((LOOPBACK, port).into());

        let guest_ep = Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Disabled)
            .transport_config(world_transport_config())
            .bind()
            .await?;
        let guest = Guest::with_endpoint(guest_ep, invite).await?;

        let mut client = TcpStream::connect(guest.address()).await?;
        let _ = client.set_nodelay(true);
        client.write_all(&minecraft_login("ChunkRunner")).await?;
        client.write_all(&burst).await?;
        client.shutdown().await?;

        let mut echoed = Vec::new();
        client.read_to_end(&mut echoed).await?;
        assert_eq!(echoed, burst);
        fake_server.await??;
        Ok(())
    })
    .await?
}
