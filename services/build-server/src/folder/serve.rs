use super::*;
use crate::{Service, store::Store};
use std::io::BufReader;

impl Service {
    pub(crate) fn serve_folder(
        &self,
        wire: &mut (impl Read + Write),
        peer: Option<&str>,
        socket: &impl AsFd,
        stop: &Cancellation,
        live_usage: bool,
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
            live_usage,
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
    live_usage: bool,
}

impl<W: Read + Write> Connection<'_, W> {
    fn update(&mut self, event: WorkerEvent) -> Result<()> {
        match event {
            WorkerEvent::Stage(label) => self.stage(label),
            WorkerEvent::Progress { done, total } => {
                let unit = if total == 1 { "package" } else { "packages" };
                self.stage(&format!("Building · {done} of {total} {unit}"))
            }
            WorkerEvent::Usage(sample) => {
                ensure!(!self.stop.cancelled(), "The build was cancelled.");
                if let Some(job) = &mut self.job {
                    job.usage(sample)?;
                }
                if self.live_usage {
                    send(self.wire, &Reply::Usage(sample))?;
                }
                Ok(())
            }
        }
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
        // client namespace here so no Cargo job can write the private store.
        let client = files::digest(format!("folder/v1/{peer}").as_bytes())?;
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

        let output = tempfile::tempdir_in(&service.state.cache)?;
        self.stage("Waiting for the build server")?;
        let queue = Instant::now();
        let stop = self.stop;
        let built = service.engine.run_folder(stop, |threads| {
            let queued_ms = (waiting + queue.elapsed()).as_millis() as u64;
            let start = Instant::now();
            self.stage("Building")?;
            #[cfg(test)]
            let worker = &service.folder_worker;
            #[cfg(not(test))]
            let worker = crate::folder_worker::build;
            let work = worker(
                &store.source,
                &store.target,
                &request.plan,
                output.path(),
                threads,
                stop,
                &mut |event| self.update(event),
            )?;
            Ok(Built {
                reused: work.reused,
                processors: threads,
                cpu_ms: work.cpu_ms,
                peak_kib: work.peak_kib,
                queued_ms,
                build_ms: start.elapsed().as_millis() as u64,
            })
        })?;
        let report = built.report(&request.plan)?;
        if let Some(job) = &mut self.job {
            job.record.report = Some(report);
        }
        self.stage("Returning files")?;
        let start = Instant::now();
        send(self.wire, &Reply::Programs { request: id, built })?;
        let (bytes, digest) = outputs::write(self.wire, &request.plan, output.path())?;
        ensure!(
            receive::<bool>(self.wire)?,
            "The other computer did not receive the programs."
        );
        transfer.downloaded_files = request.plan.outputs.len() as u64 + 1;
        transfer.downloaded_bytes = bytes;
        transfer.download_ms = start.elapsed().as_millis() as u64;
        if let Some(job) = &mut self.job {
            job.record.transfer = transfer.clone();
        }
        send(self.wire, &Reply::Done { digest, transfer })
    }
}
