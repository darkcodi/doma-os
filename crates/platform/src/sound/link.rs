//! A connection to PipeWire of its own, for something that only goes on while somebody needs it. It ends with this value.

use super::pipewire::{Refusal, message};
use super::wire::{self, Reader, Writer, command};
use std::path::Path;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

#[derive(Debug)]
pub(super) struct Link {
    stream: UnixStream,
    buffer: Vec<u8>,
}

/// What comes from PipeWire.
pub(super) enum Arrived {
    Command {
        command: u32,
        tag: u32,
        values: Vec<u8>,
    },
    /// What a microphone hears.
    Sound(Vec<u8>),
}

const HELLO: u32 = 0;
const NAME: u32 = 1;
/// The first tag for whoever uses the connection.
pub(super) const FIRST: u32 = 2;
/// What PipeWire calls it. Its sounds aren't those of an app.
pub(super) const OWN_NAME: &str = "Doma";

impl Link {
    pub async fn open(socket: &Path) -> Result<Link, Refusal> {
        let stream = UnixStream::connect(socket).await;
        let mut link = Link {
            stream: stream.map_err(|_| Refusal::Lost)?,
            buffer: Vec::new(),
        };
        // PipeWire asks for a cookie of this length and doesn't look at it.
        let hello = Writer::default().number(wire::VERSION).bytes(&[0; 256]);
        link.send(&hello.message(command::AUTH, HELLO)).await?;
        let version = Reader::new(&link.answer(HELLO).await?).number();
        // The upper half has flags about shared memory.
        if version.unwrap_or(0) & 0xffff < wire::OLDEST {
            return Err(Refusal::Lost);
        }
        let name = Writer::default().properties(&[("application.name", OWN_NAME)]);
        link.send(&name.message(command::SET_CLIENT_NAME, NAME))
            .await?;
        Ok(link)
    }

    pub async fn send(&mut self, messages: &[u8]) -> Result<(), Refusal> {
        let sent = self.stream.write_all(messages).await;
        sent.map_err(|_| Refusal::Lost)
    }

    /// Waits for whatever comes next.
    pub async fn next(&mut self) -> Result<Arrived, Refusal> {
        loop {
            if let Some(message) = message(&mut self.buffer) {
                let message = message.map_err(|()| Refusal::Lost)?;
                let (head, content) = message.split_at(wire::HEAD);
                if head[4..8] != wire::NONE.to_be_bytes() {
                    return Ok(Arrived::Sound(content.to_vec()));
                }
                let mut values = Reader::new(content);
                let (Some(command), Some(tag)) = (values.number(), values.number()) else {
                    return Err(Refusal::Lost);
                };
                let values = values.rest().to_vec();
                return Ok(Arrived::Command {
                    command,
                    tag,
                    values,
                });
            }
            match self.stream.read_buf(&mut self.buffer).await {
                Ok(0) | Err(_) => return Err(Refusal::Lost),
                Ok(_) => {}
            }
        }
    }

    /// Waits for the answer to the message with this tag. What comes before it is of no interest.
    pub async fn answer(&mut self, wanted: u32) -> Result<Vec<u8>, Refusal> {
        loop {
            if let Arrived::Command {
                command,
                tag,
                values,
            } = self.next().await?
                && (tag == wanted || command == command::PLAYBACK_STREAM_KILLED)
            {
                match command {
                    command::REPLY => return Ok(values),
                    command::ERROR => {
                        let code = Reader::new(&values).number().unwrap_or(0);
                        return Err(Refusal::Code(code));
                    }
                    // Its device has gone.
                    command::PLAYBACK_STREAM_KILLED => return Err(Refusal::Code(5)),
                    _ => {}
                }
            }
        }
    }
}
