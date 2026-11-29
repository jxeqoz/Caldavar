use std::io;

use anyhow::{Context, bail};
use tokio::io::{AsyncRead, AsyncReadExt};

pub const MAX_FRAME: usize = 16_384;

pub struct PacketWriter(Vec<u8>);

impl PacketWriter {
    pub fn new(opcode: u16) -> Self {
        let mut buffer = Vec::with_capacity(64);
        buffer.extend_from_slice(&[0, 0]);
        buffer.extend_from_slice(&opcode.to_le_bytes());
        Self(buffer)
    }

    // CPacket::WriteByte `0x180972ED0`
    pub fn u8(mut self, value: u8) -> Self {
        self.0.push(value);
        self
    }

    pub fn bool(self, value: bool) -> Self {
        self.u8(u8::from(value))
    }

    // CPacket::WriteShort `0x180972E20`
    pub fn u16(mut self, value: u16) -> Self {
        self.0.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub fn i16(mut self, value: i16) -> Self {
        self.0.extend_from_slice(&value.to_le_bytes());
        self
    }

    // CPacket::WriteInt `0x180972D70`
    pub fn i32(mut self, value: i32) -> Self {
        self.0.extend_from_slice(&value.to_le_bytes());
        self
    }

    pub fn f32(mut self, value: f32) -> Self {
        self.0.extend_from_slice(&value.to_le_bytes());
        self
    }

    // CPacket::WriteString `0x180972F80`
    pub fn str(mut self, value: &str) -> Self {
        self.0.extend(value.bytes().filter(|byte| *byte != 0));
        self.0.push(0);
        self
    }

    pub fn bytes(mut self, value: &[u8]) -> Self {
        self.0.extend_from_slice(value);
        self
    }

    pub fn finish(mut self) -> Vec<u8> {
        let length = (self.0.len() - 2) as u16;
        self.0[..2].copy_from_slice(&length.to_le_bytes());
        self.0
    }
}

pub struct PacketReader<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> PacketReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, position: 0 }
    }

    fn take(&mut self, count: usize) -> anyhow::Result<&'a [u8]> {
        let end = self.position + count;
        if end > self.data.len() {
            bail!("packet too short: wanted {count} bytes at offset {}", self.position);
        }
        let slice = &self.data[self.position..end];
        self.position = end;
        Ok(slice)
    }

    pub fn u8(&mut self) -> anyhow::Result<u8> {
        Ok(self.take(1)?[0])
    }

    pub fn bool(&mut self) -> anyhow::Result<bool> {
        Ok(self.u8()? != 0)
    }

    pub fn u16(&mut self) -> anyhow::Result<u16> {
        let bytes = self.take(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    pub fn i32(&mut self) -> anyhow::Result<i32> {
        let bytes = self.take(4)?;
        Ok(i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    pub fn str(&mut self) -> anyhow::Result<String> {
        let rest = &self.data[self.position..];
        let end = rest.iter().position(|byte| *byte == 0).context("unterminated string")?;
        let text = String::from_utf8_lossy(&rest[..end]).into_owned();
        self.position += end + 1;
        Ok(text)
    }
}

pub async fn read_frame<R: AsyncRead + Unpin>(reader: &mut R) -> io::Result<Option<(u16, Vec<u8>)>> {
    let mut header = [0u8; 2];
    match reader.read_exact(&mut header).await {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    let length = u16::from_le_bytes(header) as usize;
    if length < 2 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame shorter than its opcode"));
    }
    let mut payload = vec![0u8; length];
    reader.read_exact(&mut payload).await?;
    let opcode = u16::from_le_bytes([payload[0], payload[1]]);
    payload.drain(..2);
    Ok(Some((opcode, payload)))
}
