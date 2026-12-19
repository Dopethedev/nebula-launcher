use std::{io::Cursor, net::Ipv4Addr};

use anyhow::{Context, Result, ensure};
use tokio::io::{AsyncRead, AsyncReadExt};

pub const LOOPBACK: Ipv4Addr = Ipv4Addr::LOCALHOST;

const MAX_INITIAL_PACKET: usize = 4096;
const STATUS: u32 = 1;
const LOGIN: u32 = 2;

pub async fn check_guest(
    reader: &mut (impl AsyncRead + Unpin),
    invited_name: &str,
) -> Result<Vec<u8>> {
    let (mut prefix, payload) = read_packet(reader).await?;
    let mut handshake = Packet::new(&payload);
    ensure!(handshake.varint()? == 0, "Expected a Minecraft handshake");
    handshake.varint()?;
    handshake.string(255)?;
    handshake.bytes(2)?;
    let intent = handshake.varint()?;
    ensure!(
        handshake.finished(),
        "Unexpected data in Minecraft handshake"
    );
    prefix.extend(payload);

    // Status pings only see the world after the invite has been verified.
    if intent == STATUS {
        return Ok(prefix);
    }
    ensure!(intent == LOGIN, "Unsupported Minecraft connection");

    let (length, payload) = read_packet(reader).await?;
    let mut login = Packet::new(&payload);
    ensure!(login.varint()? == 0, "Expected a Minecraft login packet");
    ensure!(
        login.string(16)?.eq_ignore_ascii_case(invited_name),
        "Guest must use the invited Minecraft username"
    );
    prefix.extend(length);
    prefix.extend(payload);
    Ok(prefix)
}

async fn read_packet(reader: &mut (impl AsyncRead + Unpin)) -> Result<(Vec<u8>, Vec<u8>)> {
    let mut encoded = Vec::with_capacity(5);
    loop {
        let byte = reader.read_u8().await?;
        encoded.push(byte);
        ensure!(encoded.len() <= 5, "Invalid Minecraft packet length");
        if byte & 0x80 == 0 {
            break;
        }
    }
    let size = usize::try_from(Packet::new(&encoded).varint()?)?;
    ensure!(
        (1..=MAX_INITIAL_PACKET).contains(&size),
        "Minecraft packet is too large"
    );
    let mut payload = vec![0; size];
    reader.read_exact(&mut payload).await?;
    Ok((encoded, payload))
}

struct Packet<'a>(Cursor<&'a [u8]>);

impl<'a> Packet<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self(Cursor::new(bytes))
    }

    fn bytes(&mut self, count: usize) -> Result<&'a [u8]> {
        let start = self.0.position() as usize;
        let end = start
            .checked_add(count)
            .context("Invalid Minecraft packet length")?;
        let bytes = self
            .0
            .get_ref()
            .get(start..end)
            .context("Incomplete Minecraft packet")?;
        self.0.set_position(end as u64);
        Ok(bytes)
    }

    fn varint(&mut self) -> Result<u32> {
        let mut value = 0;
        for shift in (0..35).step_by(7) {
            let byte = self.bytes(1)?[0];
            ensure!(shift < 28 || byte <= 15, "Invalid Minecraft VarInt");
            value |= u32::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        unreachable!("the fifth byte either finishes the VarInt or is rejected")
    }

    fn string(&mut self, max_bytes: usize) -> Result<&'a str> {
        let count = usize::try_from(self.varint()?)?;
        ensure!(count <= max_bytes, "Minecraft string is too long");
        Ok(std::str::from_utf8(self.bytes(count)?)?)
    }

    fn finished(&self) -> bool {
        self.0.position() as usize == self.0.get_ref().len()
    }
}
