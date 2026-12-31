use super::*;
use crate::{Service, store::Store};
use doma_build_engine::Event;
use std::io::BufReader;

impl Service {
    pub(crate) fn serve_folder(
        &self,
        wire: &mut (impl Read + Write),
        peer: Option<&str>,
        socket: &impl AsFd,
        stop: &Cancellation,
    ) -> Result<()> {
        let settings = self.state.settings()?;
        ensure!(
            settings.enabled
                && if peer.is_some() {
                    settings.incoming
                } else {
                    settings.mode == BuildMode::Local
                },
            "The selected build server is disabled."
        );
        send(wire, &Reply::Ready)?;
        let request: Request = receive(wire)?;
        ensure!(
            request.client.len() <= 255 && !request.client.chars().any(char::is_control),
            "Invalid computer name."
        );
        // The local launcher already owns this report and watches for cancellation.
        let mut job = peer
            .map(|_| Recorder::start(&self.state, record(request.client.clone(), None)))
            .transpose()?;
        let _watch = job
            .as_ref()
            .map(|job| {
                Watch::start(
                    &self.state,
                    &job.record.id,
                    socket,
                    stop.clone(),
                    Side::Server,
                )
            })
            .transpose()?;
        let mut connection = Connection {
            wire,
            job: job.as_mut(),
            stop,
        };
        let result = connection.run(self, peer.unwrap_or("local"), socket, request);
        if let Err(error) = &result {
            let reply = if stop.cancelled() {
                Reply::Cancelled
            } else {
                Reply::Error(format!("{error:#}").chars().take(4096).collect())
            };
            let _ = send(wire, &reply);
        }
        if let Some(job) = &mut job {
            finish(job, stop, result)
        } else {
            result
        }
    }
}

struct Connection<'a, W> {
    wire: &'a mut W,
    job: Option<&'a mut Recorder>,
    stop: &'a Cancellation,
}

impl<W: Read + Write> Connection<'_, W> {
    fn update(&mut self, event: Event) -> Result<()> {
        ensure!(!self.stop.cancelled(), "The build was cancelled.");
        let reply = match event {
            Event::Stage(label) => return self.stage(&label),
            Event::Usage(sample) => {
                if let Some(job) = &mut self.job {
                    job.usage(sample)?;
                }
                Reply::Usage(sample)
            }
            Event::Stdout(data) | Event::Stderr(data) => {
                if let Some(job) = &mut self.job {
                    job.log(&data)?;
                }
                Reply::Log(String::from_utf8_lossy(&data).into_owned())
            }
        };
        send(self.wire, &reply)
    }

    fn stage(&mut self, label: &str) -> Result<()> {
        ensure!(!self.stop.cancelled(), "The build was cancelled.");
        if let Some(job) = &mut self.job {
            job.stage(label)?;
        }
        send(self.wire, &Reply::Stage(label.into()))
    }

    fn run(
        &mut self,
        service: &Service,
        peer: &str,
        socket: &impl AsFd,
        request: Request,
    ) -> Result<()> {
        request.plan.validate()?;
        let mut transfer = Transfer {
            source_bytes: inputs::validate(&request.files)?,
            files: request.files.len() as u64,
            scan_ms: request.scan_ms,
            ..Default::default()
        };
        let id = request.id()?;
        // A Cargo client chooses its own worktree identifier. Use a separate
        // client namespace here so no Cargo job can write these build products.
        let client = files::digest(format!("folder/v3/{peer}").as_bytes())?;
        let start = Instant::now();
        let store = Store::acquire(&service.state, &client, &client, socket, || {
            self.stage("Waiting for the worktree")
        })?;
        let waiting = start.elapsed();
        self.stage("Receiving source files")?;
        let start = Instant::now();
        let missing = store.missing(&request.files)?;
        transfer.uploaded_files = missing.len() as u64;
        send(self.wire, &Reply::Missing(missing.clone()))?;
        // The sender waits for a reply. Bound compressed input too, including
        // a malicious sequence of empty blocks that would never finish.
        let limit = transfer.source_bytes + transfer.source_bytes / 8 + 1024 * 1024;
        let mut upload = BufReader::new((&mut *self.wire).take(limit));
        store.receive(&mut upload, &request.files, &missing)?;
        transfer.uploaded_bytes = limit - upload.into_inner().limit();
        transfer.upload_ms = start.elapsed().as_millis() as u64;
        self.stage("Preparing the worktree")?;
        let start = Instant::now();
        store.prepare(&request.files)?;
        transfer.prepare_ms = start.elapsed().as_millis() as u64;
        if let Some(job) = &mut self.job {
            job.record.transfer = transfer.clone();
        }

        #[cfg(test)]
        let worker = &service.folder_worker;
        #[cfg(not(test))]
        let worker = crate::folder_worker::build;
        let stop = self.stop;
        let mut trapped = false;
        let result = worker(service, &store, peer, &request.plan, stop, &mut |event| {
            trapped |= matches!(&event, Event::Stderr(line) if recipe::compiler_trap(line));
            self.update(event)
        })?;
        let mut report = result.report;
        let wait_ms = waiting.as_millis() as u64;
        report.queued_ms += wait_ms;
        report.elapsed_ms += wait_ms;
        for span in &mut report.spans {
            span.start_ms += wait_ms;
        }
        let success = report.status == 0 && !report.cancelled && !stop.cancelled();
        if let Some(job) = &mut self.job {
            job.record.report = Some(report.clone());
        }
        send(self.wire, &Reply::Report(Box::new(report)))?;
        ensure!(
            success,
            "Cargo couldn't build Doma. See the build log for details."
        );
        ensure!(!trapped, recipe::TRAP_ERROR);
        ensure!(
            result.locks.is_empty(),
            "The build changed the dependency lock."
        );
        self.stage("Returning files")?;
        let start = Instant::now();
        let files = outputs::manifest(
            &request.plan,
            &store.target,
            &service.state.cache,
            &result.artifacts,
        )?;
        let reply = Reply::Programs { request: id, files };
        send(self.wire, &reply)?;
        let Reply::Programs { files, .. } = reply else {
            unreachable!()
        };
        outputs::write(self.wire, &store.target, &files, &mut transfer)?;
        ensure!(
            receive::<bool>(self.wire)?,
            "The other computer did not receive the programs."
        );
        transfer.download_ms = start.elapsed().as_millis() as u64;
        if let Some(job) = &mut self.job {
            job.record.transfer = transfer.clone();
        }
        send(self.wire, &Reply::Done(transfer))
    }
}
