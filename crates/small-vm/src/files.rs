//! Programs that need root and the kernel's own file systems: one drive with Btrfs and one with ext4, and systemd as the only
//! other program.

use std::fs;
use std::path::PathBuf;

use clap::Args;

use crate::machine::{Machine, Shared, output};
use crate::{Common, Result};

/// Files with nothing in them take no room on this computer.
const DRIVE: u64 = 2 << 30;

#[derive(Debug, Args)]
pub struct Files {
    /// The program with the tests
    tests: PathBuf,
    #[command(flatten)]
    common: Common,
    /// Another program that the tests start. They find it in $DOMA_TEST_PROGRAMS
    #[arg(long)]
    with: Vec<PathBuf>,
    /// More words for the kernel. With idle=poll, times are close to those without a machine around it
    #[arg(long, default_value = "")]
    words: String,
}

const TEST: &str = "[Unit]
DefaultDependencies=no
[Service]
StandardOutput=append:/out/words
StandardError=append:/out/words
ExecStart=/work/tests
ExecStopPost=/work/last
";

impl Files {
    pub fn run(self) -> Result<bool> {
        let shared = Shared::new(self.common.keep.as_deref())?;
        shared.write("start", include_str!("files/start.sh"))?;
        shared.write("tests", include_str!("files/tests.sh"))?;
        shared.write("last", include_str!("files/last.sh"))?;
        shared.write("arguments", &self.common.name)?;
        for (name, content) in [
            (
                "passwd",
                "root:x:0:0:root:/root:/bin/bash\namber:x:1000:1000:Amber:/tmp/amber:/bin/bash\n",
            ),
            ("group", "root:x:0:\namber:x:1000:\n"),
            ("machine-id", "0123456789abcdef0123456789abcdef\n"),
            ("systemd/system/doma-test.service", TEST),
            (
                "systemd/system/doma-test.target",
                "[Unit]\nDefaultDependencies=no\nWants=doma-test.service\n",
            ),
        ] {
            shared.write(format!("etc/{name}"), content)?;
        }
        if fs::exists("/etc/ld.so.cache")? {
            shared.copy("/etc/ld.so.cache", "etc/ld.so.cache")?;
        }
        shared.copy(&self.tests, "program")?;
        for program in &self.with {
            let name = program.file_name().ok_or("A program needs a name.")?;
            shared.copy(program, PathBuf::from("programs").join(name))?;
        }
        let mut machine = Machine::new(&format!("systemd.unit=doma-test.target {}", self.words))?;
        machine.share(&shared)?;
        for sort in ["btrfs", "ext4"] {
            let drive = shared.folder().join(format!("{sort}.img"));
            fs::File::create(&drive)?.set_len(DRIVE)?;
            if let Err(e) = output(&format!("mkfs.{sort}"), ["-q".as_ref(), drive.as_os_str()]) {
                println!("Without {sort}: {e}.");
                continue;
            }
            let drive = format!("if=none,id={sort},format=raw,file={}", drive.display());
            machine.add(["-drive", &drive]);
            machine.plug(&format!("virtio-blk-pci,drive={sort},serial={sort}"));
        }
        machine.run(shared, self.common.time, false)
    }
}
