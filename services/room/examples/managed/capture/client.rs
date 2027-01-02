//! A single registry snapshot with no descriptor transfers. The server
//! implements PipeWire native protocol v3. Each frame has a four-word
//! header and one SPA structure. Object 0 is Core, 1 is Client and 2 is
//! our registry. No node is bound and no stream is started.
use anyhow::{Result, bail, ensure};
use pipewire::spa::pod::{Value, deserialize::PodDeserializer, serialize::PodSerializer};
use rustix::net::{RecvFlags, SendFlags, recv, send};
use std::{io::Cursor, os::unix::net::UnixStream};

pub fn nodes(socket: &UnixStream) -> Result<Vec<String>> {
    use Value::{Int, Struct};
    // Updating the client registers it and makes the server check access.
    let name = Struct(vec![
        Int(1),
        Value::String("application.name".into()),
        Value::String("Synthetic capture client".into()),
    ]);
    // Core.hello, Client.update_properties, Core.get_registry and Core.sync.
    for (seq, object, opcode, args) in [
        (0, 0, 1, vec![Int(4)]),
        (1, 1, 2, vec![name]),
        (2, 0, 5, vec![Int(3), Int(2)]),
        (3, 0, 2, vec![Int(0), Int(3)]),
    ] {
        let body = Struct(args);
        let (buffer, bytes) = PodSerializer::serialize(Cursor::new(Vec::new()), &body)
            .map_err(|_| anyhow::anyhow!("Cannot encode the registry request."))?;
        let header = [object, (opcode << 24) | bytes as u32, seq, 0];
        let mut frame: Vec<_> = header.into_iter().flat_map(u32::to_ne_bytes).collect();
        frame.extend(buffer.into_inner());
        ensure!(send(socket, &frame, SendFlags::NOSIGNAL)? == frame.len());
    }
    let mut nodes = Vec::new();
    for _ in 0..512 {
        let mut header = [0; 16];
        ensure!(
            recv(socket, &mut header, RecvFlags::WAITALL)?.0 == 16,
            "Short native header."
        );
        let word = |at| u32::from_ne_bytes(header[at..at + 4].try_into().unwrap());
        let (object, opcode, bytes) = (word(0), word(4) >> 24, word(4) & 0xffffff);
        ensure!(
            word(12) == 0 && bytes <= 65536,
            "Unexpected native message size or descriptor."
        );
        let mut data = vec![0; bytes as usize];
        ensure!(recv(socket, &mut data[..], RecvFlags::WAITALL)?.0 == data.len());
        match (object, opcode) {
            (0, 1) => {
                // PipeWire also sends unsolicited done events before the snapshot.
                if let Ok((_, Struct(fields))) = PodDeserializer::deserialize_from::<Value>(&data)
                    && fields == [Int(0), Int(3)]
                {
                    return Ok(nodes);
                }
            }
            (0, 3) => bail!("PipeWire refused the registry request."),
            (2, 0) => {
                let Ok((_, Value::Struct(fields))) =
                    PodDeserializer::deserialize_from::<Value>(&data)
                else {
                    bail!("Malformed registry event.");
                };
                let [_, _, Value::String(kind), _, Value::Struct(properties)] = fields.as_slice()
                else {
                    bail!("Missing registry fields.");
                };
                if kind == "PipeWire:Interface:Node" {
                    for pair in properties.get(1..).unwrap_or_default().chunks_exact(2) {
                        if let [Value::String(name), Value::String(value)] = pair
                            && name == "node.name"
                        {
                            nodes.push(value.clone());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    bail!("No registry synchronization within the guest limit.")
}
