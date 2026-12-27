//! Whether something plays: music, or anything else that can be heard.
//!
//! There is a connection only while somebody wants to know, so looking once costs one round trip and waiting costs nothing.

use super::pipewire::{message, socket};
use super::wire::{self, PLAYING, Reader, Writer, command};
use crate::client::PATIENCE;
use std::path::Path;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

/// A connection to PipeWire that hears when an app begins to play and when it stops.
#[derive(Debug)]
pub struct Playing {
    stream: UnixStream,
    buffer: Vec<u8>,
    now: bool,
}

const HELLO: u32 = 0;
const NAME: u32 = 1;
const LISTEN: u32 = 2;
const LIST: u32 = 3;

impl Playing {
    /// Looks once. `None` if there is no sound in this session, or if it can't be asked.
    pub async fn look() -> Option<Playing> {
        Playing::at(&socket()?).await
    }

    /// As [`look`](Playing::look), with another socket.
    pub async fn at(socket: &Path) -> Option<Playing> {
        let look = async {
            let mut playing = Playing {
                stream: UnixStream::connect(socket).await.ok()?,
                buffer: Vec::new(),
                now: false,
            };
            let hello = Writer::default()
                .number(wire::VERSION)
                .bytes(&[0; 256])
                .message(command::AUTH, HELLO);
            playing.stream.write_all(&hello).await.ok()?;
            playing.next().await?;
            Some(playing)
        };
        tokio::time::timeout(PATIENCE, look).await.ok()?
    }

    /// Whether something played when it was last asked.
    pub fn now(&self) -> bool {
        self.now
    }

    /// Returns once nothing plays any more, or once PipeWire is gone.
    pub async fn silence(mut self) {
        while self.now && self.next().await.is_some() {}
    }

    /// Waits for the next list of what plays.
    async fn next(&mut self) -> Option<()> {
        loop {
            while let Some(message) = message(&mut self.buffer) {
                let message = message.ok()?;
                let mut values = Reader::new(&message[wire::HEAD..]);
                let (Some(command), Some(tag)) = (values.number(), values.number()) else {
                    continue;
                };
                let list = Writer::default().message(command::GET_SINK_INPUTS, LIST);
                let answer = match (command, tag) {
                    (command::ERROR, _) => return None,
                    (command::REPLY, HELLO) => {
                        if values.number()? & 0xffff < wire::OLDEST {
                            return None;
                        }
                        let name = Writer::default()
                            .properties(&[("application.name", "Doma")])
                            .message(command::SET_CLIENT_NAME, NAME);
                        let listen = Writer::default()
                            .number(PLAYING)
                            .message(command::SUBSCRIBE, LISTEN);
                        [name, listen, list].concat()
                    }
                    (command::EVENT, _) => list,
                    (command::REPLY, LIST) => {
                        self.now = is_heard(values)?;
                        return Some(());
                    }
                    _ => continue,
                };
                self.stream.write_all(&answer).await.ok()?;
            }
            if self.stream.read_buf(&mut self.buffer).await.ok()? == 0 {
                return None;
            }
        }
    }
}

/// Whether anybody could hear one of these streams.
fn is_heard(mut values: Reader<'_>) -> Option<bool> {
    let mut heard = false;
    while !values.is_empty() {
        // Number, name, module, app, device, samples, channels, volume, two delays, resampling and driver
        values.skip(12)?;
        let muted = values.flag()?;
        // Properties
        values.skip(1)?;
        let paused = values.flag()?;
        // Whether there is a volume and whether it can be changed, and the format
        values.skip(3)?;
        heard |= !muted && !paused;
    }
    Some(heard)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pulseaudio::protocol::{self as pulse, Command, SinkInputInfo};
    use std::io::Cursor;
    use tokio::net::UnixListener;
    use tokio::sync::mpsc;

    fn stream(muted: bool, corked: bool) -> SinkInputInfo {
        SinkInputInfo {
            muted,
            corked,
            name: c"Playback".into(),
            cvolume: pulse::ChannelVolume::norm(2),
            ..SinkInputInfo::default()
        }
    }

    /// Answers as PipeWire does. Whatever comes from `changes` is what plays from then on.
    async fn serve(listener: UnixListener, mut changes: mpsc::Receiver<Vec<SinkInputInfo>>) {
        let mut plays = changes.recv().await.unwrap();
        let (mut client, _) = listener.accept().await.unwrap();
        let version = pulse::MAX_VERSION;
        loop {
            let mut head = [0; pulse::DESCRIPTOR_SIZE];
            tokio::select! {
                read = client.read_exact(&mut head) => if read.is_err() { return },
                next = changes.recv() => {
                    let Some(next) = next else { return };
                    plays = next;
                    let event = pulse::SubscriptionEvent {
                        event_facility: pulse::SubscriptionEventFacility::SinkInput,
                        event_type: pulse::SubscriptionEventType::Changed,
                        index: Some(1),
                    };
                    let mut news = Vec::new();
                    let command = Command::SubscribeEvent(event);
                    pulse::write_command_message(&mut news, u32::MAX, &command, version).unwrap();
                    client.write_all(&news).await.unwrap();
                    continue;
                }
            }
            let length = pulse::read_descriptor(&mut Cursor::new(&head))
                .unwrap()
                .length;
            let mut message = head.to_vec();
            message.resize(head.len() + length as usize, 0);
            client.read_exact(&mut message[head.len()..]).await.unwrap();
            let (tag, command) =
                pulse::read_command_message(&mut Cursor::new(&message), version).unwrap();
            let mut reply = Vec::new();
            match command {
                Command::Auth(_) => {
                    let auth = pulse::AuthReply {
                        version,
                        use_memfd: false,
                        use_shm: false,
                    };
                    pulse::write_reply_message(&mut reply, tag, &auth, version).unwrap();
                }
                Command::SetClientName(_) => {
                    let name = pulse::SetClientNameReply { client_id: 7 };
                    pulse::write_reply_message(&mut reply, tag, &name, version).unwrap();
                }
                Command::Subscribe(_) => pulse::write_ack_message(&mut reply, tag).unwrap(),
                Command::GetSinkInputInfoList => {
                    pulse::write_reply_message(&mut reply, tag, &plays, version).unwrap();
                }
                other => panic!("nobody told the stand-in about {other:?}"),
            }
            client.write_all(&reply).await.unwrap();
        }
    }

    #[tokio::test]
    async fn waits_until_nothing_can_be_heard_any_more() {
        let folder = tempfile::tempdir().unwrap();
        let socket = folder.path().join("native");
        assert!(Playing::at(&socket).await.is_none(), "there is no PipeWire");

        let (change, changes) = mpsc::channel(4);
        let server = tokio::spawn(serve(UnixListener::bind(&socket).unwrap(), changes));
        change
            .send(vec![stream(true, false), stream(false, false)])
            .await
            .unwrap();
        let playing = Playing::at(&socket).await.expect("it answers");
        assert!(playing.now());
        let silence = tokio::spawn(playing.silence());
        // Another song, and then a pause.
        change.send(vec![stream(false, false)]).await.unwrap();
        change.send(vec![stream(false, true)]).await.unwrap();
        tokio::time::timeout(PATIENCE, silence)
            .await
            .expect("it is silent")
            .unwrap();
        server.abort();
    }

    #[tokio::test]
    async fn a_muted_or_paused_stream_is_silence() {
        for plays in [vec![], vec![stream(true, false)], vec![stream(false, true)]] {
            let folder = tempfile::tempdir().unwrap();
            let socket = folder.path().join("native");
            let (change, changes) = mpsc::channel(1);
            let server = tokio::spawn(serve(UnixListener::bind(&socket).unwrap(), changes));
            change.send(plays).await.unwrap();
            assert!(!Playing::at(&socket).await.expect("it answers").now());
            server.abort();
        }
    }
}
