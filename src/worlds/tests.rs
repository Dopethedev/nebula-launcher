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
