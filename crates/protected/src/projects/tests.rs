use super::*;
use doma_permissions::Asking;

struct Answer(Verdict, Option<bool>);

impl Gate for Answer {
    fn look(&self, _: &Request) -> Verdict {
        self.0
    }
    fn ask(&self, _: Request) -> Asking {
        panic!("the listener must send the deadline")
    }
    fn ask_until(&self, _: Request, _: std::time::Instant) -> Asking {
        Box::pin(std::future::pending())
    }
    fn closed_inside(&self, _: &str) -> Option<bool> {
        self.1
    }
}

#[test]
fn picker_requires_current_authority() {
    let home = Path::new("/home/amber");
    let selected = home.join("Project");
    let yes = Answer(Verdict::Yes, Some(false));
    for (access, mask) in [(Access::Read, READ), (Access::Change, READ | CHANGE)] {
        let question = request(&selected, home, true, access).unwrap();
        assert_eq!(picker_rule(&yes, &question).unwrap(), mask as u64);
        for gate in [
            Answer(Verdict::Ask, Some(false)),
            Answer(Verdict::No, Some(false)),
            Answer(Verdict::EmptyFolder, Some(false)),
            Answer(Verdict::Yes, None),
            Answer(Verdict::Yes, Some(true)),
        ] {
            assert!(picker_rule(&gate, &question).is_err());
        }
    }
    for path in [
        ".config",
        ".config/doma",
        ".local/share/doma/rooms",
        ".local/share/doma/rooms/one/home/.config",
        ".local/share/doma/rooms/other/machine-id",
        "../bob",
    ] {
        assert!(request(&home.join(path), home, true, Access::Change).is_err());
    }
    assert!(hold(Path::new("/proc/self/root")).is_err());
}

#[tokio::test]
async fn only_an_explicit_timely_yes_resumes_an_open() {
    use tokio::time::{Duration, Instant};
    let question = Request::File {
        path: "~/p".into(),
        is_folder: false,
        change: false,
    };
    for verdict in [
        Verdict::Yes,
        Verdict::EmptyFolder,
        Verdict::No,
        Verdict::Ask,
    ] {
        let answer = Answer(verdict, None);
        let until = Instant::now() + Duration::from_millis(20);
        assert_eq!(
            listener::approved(&answer, question.clone(), until).await,
            verdict == Verdict::Yes
        );
        assert!(!listener::approved(&answer, question.clone(), Instant::now()).await);
    }
}

#[test]
fn all_project_checks_assemble_and_guard_both_rename_paths() {
    let maps = example_maps();
    let check = |types: &Types| {
        let mut names = Vec::new();
        for (name, code) in kernel::programs(types, &maps) {
            let code = code.unwrap();
            let uses = |table: &Table| {
                code.as_chunks::<8>()
                    .0
                    .iter()
                    .filter(|op| op[0] == 0x18 && op[4..] == table.number().to_le_bytes())
                    .count()
            };
            match name {
                "inode_rename" => assert_eq!(uses(&maps.rules), 2 * (crate::DEEP + 1)),
                "file_open" => assert!(uses(&maps.pending) > 0 && uses(&maps.answers) == 0),
                "file_post_open" => assert!(uses(&maps.answers) > 0 && uses(&maps.once) > 0),
                "file_free_security" => assert_eq!(uses(&maps.once), 1),
                "inode_free_security" => {
                    assert_eq!(uses(&maps.rules), 1);
                    assert_eq!(uses(&maps.keymap_dir), 1);
                }
                "inode_getattr" | "task_getpgid" => assert_eq!(uses(&maps.inspect), 1),
                "cred_free" => assert_eq!(uses(&maps.compositor), 1),
                #[cfg(feature = "nested-proof")]
                "sk_free_security" => assert_eq!(uses(&maps.pairs), 1),
                #[cfg(feature = "nested-proof")]
                "socket_socketpair" => assert_eq!(uses(&maps.pairs), 2),
                "socket_create"
                | "socket_bind"
                | "unix_stream_connect"
                | "socket_sendmsg"
                | "socket_recvmsg" => assert_eq!(uses(&maps.channels), 1),
                _ => assert_eq!(uses(&maps.groups), 1),
            }
            names.push(name);
        }
        for required in [
            "file_open",
            "bprm_check_security",
            "file_post_open",
            "inode_create",
            "inode_rename",
            "inode_unlink",
            "inode_link",
            "inode_symlink",
            "file_receive",
            "file_permission",
        ] {
            assert!(names.contains(&required));
        }
    };
    check(&Types::example());
    if let Ok(types) = Types::read(Path::new("/sys/kernel/btf/vmlinux")) {
        check(&types);
    }
}

fn example_maps() -> Maps {
    Maps {
        groups: Table::example(),
        inspect: Table::example(),
        compositor: Table::example(),
        pixels: Table::example(),
        keymap_dir: Table::example(),
        media: Table::example(),
        daemon: Table::example(),
        channels: Table::example(),
        #[cfg(feature = "nested-proof")]
        pairs: Table::example(),
        #[cfg(feature = "push-proof")]
        sockfs: Table::example(),
        rules: Table::example(),
        pending: Table::example(),
        answers: Table::example(),
        once: Table::example(),
    }
}

// Exercise the actual emitted instructions without asking the kernel for
// privileges. The synthetic structures have the field order of Types::example.
#[derive(Default)]
struct Machine {
    words: HashMap<u64, u64>,
    entries: HashMap<(u64, u64), u64>,
    time: u64,
}

impl Machine {
    fn read(&self, address: u64) -> u64 {
        self.words.get(&address).copied().unwrap_or_default()
    }

    fn put(&mut self, table: u64, key: u64, value: &[u64]) {
        let address = 0x100000 + self.words.len() as u64 * 32;
        let address = *self.entries.entry((table, key)).or_insert(address);
        for (i, word) in value.iter().enumerate() {
            self.words.insert(address + i as u64 * 8, *word);
        }
    }

    fn node(&mut self, at: u64, parent: u64, kind: u32, links: u64) {
        self.words.extend([
            (at + 8, at + 32),
            (at + 16, parent),
            (at + 32, kind as u64),
            (at + 40, links),
        ]);
    }

    fn run(&mut self, maps: &Maps, code: &[u8], args: &[u64]) -> bool {
        let mut r = [0u64; 11];
        r[1] = 0x100;
        r[10] = 0x10000;
        for i in 0..8 {
            self.words.insert(
                0x100 + 8 * i,
                args.get(i as usize).copied().unwrap_or_default(),
            );
        }
        let ops = code.as_chunks::<8>().0;
        let mut pc = 0;
        loop {
            let [op, reg, lo, hi, a, b, c, d] = ops[pc];
            pc += 1;
            let off = i16::from_le_bytes([lo, hi]) as i64;
            let number = i32::from_le_bytes([a, b, c, d]) as u64;
            let dst = (reg & 15) as usize;
            let src = (reg >> 4) as usize;
            match op {
                0x18 => {
                    r[dst] = number;
                    pc += 1;
                }
                0x79 | 0x61 | 0x69 => r[dst] = self.read(r[src].wrapping_add_signed(off)),
                0x7b => {
                    self.words.insert(r[dst].wrapping_add_signed(off), r[src]);
                }
                0xbf => r[dst] = r[src],
                0xbc => r[dst] = r[src] & 0xffff_ffff,
                0xb7 => r[dst] = number,
                0x07 => r[dst] = r[dst].wrapping_add(number),
                0x57 => r[dst] &= number,
                0x67 => r[dst] <<= number,
                0x85 => {
                    let key = self.read(r[2]);
                    r[0] = match number {
                        1 => *self.entries.get(&(r[1], key)).unwrap_or(&0),
                        2 => {
                            let n = if r[1] == maps.pending.number() as u64 {
                                3
                            } else {
                                1
                            };
                            let v = [self.read(r[3]), self.read(r[3] + 8), self.read(r[3] + 16)];
                            self.put(r[1], key, &v[..n]);
                            0
                        }
                        3 => {
                            if self.entries.remove(&(r[1], key)).is_some() {
                                0
                            } else {
                                (-libc::ENOENT) as u64
                            }
                        }
                        14 => (55 << 32) | 27,
                        80 => 123,
                        158 | 175 => 0x9000, // This task and its current pt_regs.
                        113 => {
                            assert_eq!(r[2], 4);
                            self.words.insert(r[1], self.read(r[3]) & 0xffff_ffff);
                            0
                        }
                        125 => {
                            self.time += 1;
                            self.time
                        }
                        _ => panic!("helper {number}"),
                    };
                    r[1..=5].fill(0);
                }
                0x95 => return r[0] == 0,
                jump if jump & 7 == 5 => {
                    let rhs = if jump & 8 == 0 { number } else { r[src] };
                    if match jump & 0xf0 {
                        0 => true,
                        0x10 => r[dst] == rhs,
                        0x40 => r[dst] & rhs != 0,
                        0x50 => r[dst] != rhs,
                        _ => panic!("jump {jump}"),
                    } {
                        pc = pc.checked_add_signed(off as isize).unwrap();
                    }
                }
                _ => panic!("instruction {op}"),
            }
        }
    }
}

#[test]
fn only_the_displays_own_non_executable_anonymous_buffers_can_be_painted() {
    let maps = example_maps();
    let programs: HashMap<_, _> = kernel::programs(&Types::example(), &maps)
        .map(|(name, code)| (name, code.unwrap()))
        .collect();
    let run = |m: &mut Machine, hook: &str, args: &[u64]| m.run(&maps, &programs[hook], args);
    let mut m = Machine::default();
    let (file, node, area, attr, shmem) = (0x1000, 0x2000, 0x3000, 0x4000, 0x5000);
    m.node(node, node, libc::S_IFREG, 0);
    let inode = node + 32;
    let seals = libc::F_SEAL_EXEC as u64;
    // The fixture models current->cred and orig_ax at the same address.
    let cred = libc::SYS_ftruncate as u64;
    m.words.extend([
        (file, inode),
        (file + 8, node),
        (file + 16, 3),
        (file + 32, cred),
        (inode + 16, shmem),
        (inode - 8, seals),
        (area, file),
        (attr, 8),
        (0x9000, cred),
    ]);
    m.put(maps.groups.number() as u64, 123, &[111]);
    let paint = [file, 3, 3, libc::MAP_SHARED as u64];
    assert!(!run(&mut m, "mmap_file", &paint));
    assert!(!run(&mut m, "file_truncate", &[file]));
    m.put(maps.pixels.number() as u64, 123, &[shmem, 0x6000]);
    assert!(run(&mut m, "file_truncate", &[file]));
    assert!(run(&mut m, "inode_setattr", &[0, node, attr]));
    m.words.insert(attr, 9);
    assert!(!run(&mut m, "inode_setattr", &[0, node, attr]));
    m.words.insert(inode - 8, seals | 6);
    assert!(run(&mut m, "mmap_file", &paint));
    assert!(run(&mut m, "file_mprotect", &[area, 3, 3]));
    assert!(!run(&mut m, "file_mprotect", &[area, 5, 5]));
    assert!(!run(&mut m, "mmap_file", &[file, 5, 5, 1]));
    assert!(!run(&mut m, "mmap_file", &[file, 3, 3, 2]));
    assert!(!run(&mut m, "mmap_file", &[file, 3, 3, 1, 1]));
    for hook in ["file_open", "file_post_open", "file_receive"] {
        assert!(!run(&mut m, hook, &[file]));
    }
    for mode in [2, 4] {
        assert!(!run(&mut m, "file_permission", &[file, mode]));
    }
    for (at, bad) in [
        (file + 16, 1),
        (file + 32, cred + 1),
        (inode - 8, 0),
        (inode - 8, seals | libc::F_SEAL_WRITE as u64),
        (inode, (libc::S_IFREG | 0o100) as u64),
        (inode, libc::S_IFCHR as u64),
        (inode + 8, 1),
        (inode + 16, shmem + 1),
    ] {
        let old = m.words.insert(at, bad).unwrap();
        assert!(!run(&mut m, "mmap_file", &paint));
        assert!(!run(&mut m, "file_truncate", &[file]));
        m.words.insert(at, old);
    }
    // Keep the old path-based write grant without enabling the new syscall.
    m.words.extend([(inode + 16, shmem + 1), (inode + 8, 1)]);
    m.put(maps.rules.number() as u64, inode, &[(READ | CHANGE) as u64]);
    assert!(!run(&mut m, "file_truncate", &[file]));
    m.words.insert(0x9000, libc::SYS_openat as u64);
    assert!(run(&mut m, "file_truncate", &[file]));
}

#[test]
fn a_private_bitmap_must_be_unlinked_on_this_displays_runtime_mount() {
    let maps = example_maps();
    let programs: HashMap<_, _> = kernel::programs(&Types::example(), &maps)
        .map(|(name, code)| (name, code.unwrap()))
        .collect();
    let run = |m: &mut Machine, hook: &str, args: &[u64]| m.run(&maps, &programs[hook], args);
    let mut m = Machine::default();
    let (file, node, area, attr, shmem, runtime) = (0x1000, 0x2000, 0x3000, 0x4000, 0x5000, 0x6000);
    let inode = node + 32;
    let cred = libc::SYS_ftruncate as u64;
    m.node(node, node, libc::S_IFREG | 0o600, 1);
    m.words.extend([
        (file, inode),
        (file + 8, node),
        (file + 16, 3),
        (file + 32, cred),
        (inode + 16, runtime),
        (area, file),
        (attr, 8),
        (0x9000, cred),
    ]);
    m.put(maps.groups.number() as u64, 123, &[111]);
    m.put(maps.pixels.number() as u64, 123, &[shmem, runtime]);
    let paint = [file, 3, 3, libc::MAP_SHARED as u64];
    assert!(!run(&mut m, "file_truncate", &[file]));
    assert!(!run(&mut m, "mmap_file", &paint));
    m.words.insert(inode + 8, 0);
    assert!(run(&mut m, "file_truncate", &[file]));
    assert!(run(&mut m, "inode_setattr", &[0, node, attr]));
    assert!(run(&mut m, "mmap_file", &paint));
    assert!(run(&mut m, "file_mprotect", &[area, 3, 3]));
    assert!(!run(&mut m, "file_mprotect", &[area, 5, 5]));
    assert!(!run(&mut m, "mmap_file", &[file, 5, 5, 1]));
    assert!(!run(&mut m, "mmap_file", &[file, 3, 3, 2]));
    assert!(!run(&mut m, "file_receive", &[file]));
    m.words.insert(attr, 9);
    assert!(!run(&mut m, "inode_setattr", &[0, node, attr]));
    for (at, bad) in [
        (file + 16, 1),
        (file + 32, cred + 1),
        (inode, (libc::S_IFREG | 0o100) as u64),
        (inode, libc::S_IFCHR as u64),
        (inode + 8, 2),
        (inode + 16, runtime + 1),
        (inode + 16, shmem), // An ordinary memfd still needs its execution seal.
    ] {
        let old = m.words.insert(at, bad).unwrap();
        assert!(!run(&mut m, "mmap_file", &paint));
        assert!(!run(&mut m, "file_truncate", &[file]));
        m.words.insert(at, old);
    }
    m.words.insert(inode + 8, 1);
    m.put(maps.rules.number() as u64, inode, &[(READ | CHANGE) as u64]);
    assert!(!run(&mut m, "file_truncate", &[file]));
    m.words.insert(0x9000, libc::SYS_openat as u64);
    assert!(run(&mut m, "file_truncate", &[file]));
}

#[test]
fn native_capture_admits_only_daemon_events_and_fixed_buffers_on_the_pinned_socket() {
    let maps = example_maps();
    let programs: HashMap<_, _> = kernel::programs(&Types::example(), &maps)
        .map(|(name, code)| (name, code.unwrap()))
        .collect();
    let run = |m: &mut Machine, hook: &str, args: &[u64]| m.run(&maps, &programs[hook], args);
    let mut m = Machine::default();
    m.put(maps.groups.number() as u64, 123, &[0]);
    m.put(maps.channels.number() as u64, 123, &[0, 0, 0, 0, 42]);
    m.put(maps.media.number() as u64, 123, &[111, 222, 333, 7, 0]);
    m.words
        .extend([(0x9000, libc::SYS_recvmsg as u64), (0x9008, 7)]);
    m.put(maps.daemon.number() as u64, 444, &[123]);
    let (socket, sk, msg, file, inode, area) = (0x1000, 0x2000, 0x3000, 0x4000, 0x5000, 0x6000);
    m.words.extend([
        (socket, sk),
        (msg, 16),
        (file, inode),
        (file + 16, 3),
        (file + 32, 444),
        (file + 40, 333),
        (area, file),
    ]);
    for cookie in [111, 0, 42, 112] {
        m.words.insert(sk, cookie);
        assert_eq!(run(&mut m, "socket_recvmsg", &[socket, msg]), cookie == 111);
        assert!(!run(&mut m, "socket_sendmsg", &[socket, msg]));
    }
    assert!(run(&mut m, "file_receive", &[file]));
    assert!(run(&mut m, "file_permission", &[file, libc::W_OK as u64]));
    m.words.insert(file + 32, 445);
    assert!(!run(&mut m, "file_receive", &[file]));
    m.words.insert(file + 32, 444);
    m.words.insert(file + 40, 334);
    assert!(!run(&mut m, "file_receive", &[file]));
    let seals = (libc::F_SEAL_SEAL | libc::F_SEAL_SHRINK | libc::F_SEAL_GROW) as u64;
    m.words.extend([
        (inode, libc::S_IFREG as u64),
        (inode + 8, 0),
        (inode + 16, 222),
        (inode - 8, seals),
    ]);
    assert!(run(&mut m, "file_receive", &[file]));
    assert!(!run(&mut m, "file_receive", &[file, 1]));
    let dentry = 0x7000;
    m.words.extend([(file + 8, dentry), (dentry + 8, inode)]);
    for hook in ["file_open", "file_post_open"] {
        assert!(!run(&mut m, hook, &[file]));
    }
    for (at, bad) in [
        (file + 16, 1),
        (file + 32, 445),
        (inode, libc::S_IFCHR as u64),
        (inode, libc::S_IFSOCK as u64),
        (inode + 8, 1),
        (inode + 16, 223),
        (inode - 8, 0),
        (inode - 8, 6),
    ] {
        let old = m.words.insert(at, bad).unwrap();
        assert!(!run(&mut m, "file_receive", &[file]));
        m.words.insert(at, old);
    }
    assert!(run(
        &mut m,
        "mmap_file",
        &[file, 0, 3, libc::MAP_SHARED as u64]
    ));
    assert!(!run(
        &mut m,
        "mmap_file",
        &[file, 0, 3, libc::MAP_PRIVATE as u64]
    ));
    assert!(!run(
        &mut m,
        "file_mprotect",
        &[area, 0, libc::PROT_EXEC as u64]
    ));
    assert!(run(&mut m, "cred_free", &[444]));
    assert!(!run(&mut m, "file_receive", &[file]));
}

#[cfg(feature = "nested-proof")]
#[test]
fn only_live_private_pairs_of_the_signed_guest_exchange_messages() {
    let maps = example_maps();
    let programs: HashMap<_, _> = kernel::programs(&Types::example(), &maps)
        .map(|(name, code)| (name, code.unwrap()))
        .collect();
    let run = |m: &mut Machine, hook: &str, args: &[u64]| m.run(&maps, &programs[hook], args);
    let mut m = Machine::default();
    let (a, b, left, right, msg, status, inherited) =
        (0x1000, 0x1100, 0x1200, 0x1300, 0x1400, 0x1500, 0x1600);
    for (socket, sk) in [(a, left), (b, right), (status, inherited)] {
        m.words.extend([
            (socket, sk),
            (socket + 8, libc::SOCK_SEQPACKET as u64),
            (sk + 8, libc::AF_UNIX as u64),
        ]);
    }
    let channels = maps.channels.number() as u64;
    let pairs = maps.pairs.number() as u64;
    m.put(channels, 123, &[0, 42, 1, 0]); // ordinary signed image
    assert!(run(&mut m, "socket_socketpair", &[a, b]));
    assert!(!m.entries.contains_key(&(pairs, left)));
    m.put(channels, 123, &[0, 42, kernel::PRIVATE_MESSAGES as u64, 0]);
    assert!(!run(&mut m, "socket_socketpair", &[a, b, 1]));
    for (at, bad) in [(a + 8, libc::SOCK_STREAM), (left + 8, libc::AF_INET)] {
        let previous = m.words.insert(at, bad as u64).unwrap();
        assert!(!run(&mut m, "socket_socketpair", &[a, b]));
        m.words.insert(at, previous);
    }
    assert!(run(&mut m, "socket_socketpair", &[a, b]));
    for (hook, syscall) in [
        ("socket_sendmsg", libc::SYS_sendmsg),
        ("socket_recvmsg", libc::SYS_recvmsg),
    ] {
        m.words
            .extend([(0x9000, syscall as u64), (msg, 0), (inherited, 0)]);
        assert!(run(&mut m, hook, &[a, msg]));
        assert!(run(&mut m, hook, &[b, msg]));
        assert!(!run(&mut m, hook, &[status, msg]));
        // No explicit rights or forged credentials. The kernel may put
        // credentials in the receiving buffer.
        m.words.insert(msg, 32);
        assert_eq!(run(&mut m, hook, &[a, msg]), syscall == libc::SYS_recvmsg);
        assert!(!run(&mut m, hook, &[status, msg]));
        m.words.insert(inherited, 42);
        assert!(run(&mut m, hook, &[status, msg]));
    }
    m.words.insert(msg, 0);
    m.put(pairs, left, &[124]);
    assert!(!run(&mut m, "socket_recvmsg", &[a, msg]));
    assert!(run(&mut m, "sk_free_security", &[right]));
    assert!(!run(&mut m, "socket_recvmsg", &[b, msg]));
    m.words.insert(0x9000, libc::SYS_recvfrom as u64);
    assert!(run(&mut m, "socket_recvmsg", &[b, msg]));
}

#[cfg(feature = "nested-proof")]
#[test]
fn one_user_namespace_per_verified_group_preserves_prior_refusals() {
    let maps = example_maps();
    let permit = Table::example();
    let code = kernel::user_namespace(&maps.groups, &permit, None, &Types::example()).unwrap();
    let mut m = Machine::default();
    m.put(permit.number() as u64, 123, &[1]);
    assert!(m.run(&maps, &code, &[0, 0]));
    m.put(maps.groups.number() as u64, 123, &[1]);
    assert!(!m.run(&maps, &code, &[0, 1]));
    assert!(m.run(&maps, &code, &[0, 0]));
    assert!(!m.run(&maps, &code, &[0, 0]));
}

#[cfg(feature = "nested-proof")]
#[test]
fn only_the_mapping_task_can_write_and_consume_its_unshare() {
    let maps = example_maps();
    let (first, next) = (Table::example(), Table::example());
    let types = Types::example();
    let code = kernel::user_namespace(&maps.groups, &first, Some(&next), &types).unwrap();
    let mut m = Machine::default();
    m.put(maps.groups.number() as u64, 123, &[1]);
    m.put(first.number() as u64, 123, &[1]);
    m.words.insert(0x9008, libc::CLONE_NEWUSER as u64);
    m.words.insert(0x9000, libc::SYS_unshare as u64);
    assert!(!m.run(&maps, &code, &[0, 0]));
    m.words.insert(0x9000, libc::SYS_clone as u64);
    m.words.insert(0x9008, ZYGOTE_FLAGS as u64);
    assert!(!m.run(&maps, &code, &[0, 0]));
    m.words
        .insert(0x9008, (libc::CLONE_NEWUSER | libc::SIGCHLD) as u64);
    assert!(m.run(&maps, &code, &[0, 0]));
    m.put(
        next.number() as u64,
        (55 << 32) | 27,
        &[libc::SYS_unshare as u64],
    );
    assert!(!m.run(&maps, &code, &[0, 0]));
    m.words.insert(0x9008, ZYGOTE_FLAGS as u64);
    assert!(!m.run(&maps, &code, &[0, 0]));
    m.words.insert(0x9000, libc::SYS_unshare as u64);
    m.words.insert(0x9008, libc::CLONE_NEWUSER as u64);
    assert!(!m.run(&maps, &code, &[0, 1]));
    assert!(m.run(&maps, &code, &[0, 0]));
    assert!(!m.run(&maps, &code, &[0, 0]));

    let programs: HashMap<_, _> = kernel::programs(&types, &maps)
        .map(|(name, code)| (name, code.unwrap()))
        .collect();
    let (file, node) = (0x1000, 0x1100);
    m.node(node, node, libc::S_IFREG, 1);
    m.words
        .extend([(file, node + 32), (file + 8, node), (file + 16, 2)]);
    for tid in [26, 27] {
        m.put(
            maps.rules.number() as u64,
            node + 32,
            &[(tid << 32) | mapping::MAP as u64],
        );
        for hook in ["file_open", "file_post_open", "file_permission"] {
            assert_eq!(m.run(&maps, &programs[hook], &[file, 0]), tid == 27);
        }
        assert!(!m.run(&maps, &programs["file_truncate"], &[file]));
    }
    m.words.insert(file + 16, 3);
    assert!(!m.run(&maps, &programs["file_open"], &[file]));
}

#[cfg(feature = "nested-proof")]
#[test]
fn only_the_selected_parent_gets_one_isolated_zygote() {
    let maps = example_maps();
    let (first, next) = (Table::example(), Table::example());
    let code =
        kernel::user_namespace(&maps.groups, &first, Some(&next), &Types::example()).unwrap();
    let mut m = Machine::default();
    m.put(maps.groups.number() as u64, 123, &[1]);
    m.words.extend([
        (0x9000, libc::SYS_clone as u64),
        (0x9008, ZYGOTE_FLAGS as u64),
    ]);
    let permit = |m: &mut Machine, tid| {
        m.put(
            next.number() as u64,
            (55 << 32) | tid,
            &[libc::SYS_clone as u64],
        )
    };
    permit(&mut m, 26u64);
    assert!(!m.run(&maps, &code, &[0, 0]));
    permit(&mut m, 27);
    m.words.extend([
        (0x9000, libc::SYS_unshare as u64),
        (0x9008, libc::CLONE_NEWUSER as u64),
    ]);
    assert!(!m.run(&maps, &code, &[0, 0]));
    m.words.insert(0x9000, libc::SYS_clone as u64);
    for difference in [
        libc::CLONE_NEWNET as u64,
        libc::CLONE_NEWPID as u64,
        libc::CLONE_NEWNS as u64,
        libc::CLONE_NEWCGROUP as u64,
        1 << 40,
    ] {
        m.words.insert(0x9008, ZYGOTE_FLAGS as u64 ^ difference);
        assert!(!m.run(&maps, &code, &[0, 0]));
    }
    m.words.insert(0x9008, ZYGOTE_FLAGS as u64);
    assert!(!m.run(&maps, &code, &[0, 1]));
    assert!(m.run(&maps, &code, &[0, 0]));
    assert!(!m.run(&maps, &code, &[0, 0]));
}

#[cfg(feature = "nested-proof")]
#[test]
fn only_the_current_task_can_check_its_capability_drop() {
    let maps = example_maps();
    let code = kernel::own_capabilities(&maps.groups).unwrap();
    let mut m = Machine::default();
    assert!(m.run(&maps, &code, &[0x8000]));
    m.put(maps.groups.number() as u64, 123, &[1]);
    assert!(!m.run(&maps, &code, &[0x8000]));
    assert!(!m.run(&maps, &code, &[0x9000, 0, 0, 0, 1]));
    assert!(m.run(&maps, &code, &[0x9000]));
}

#[cfg(feature = "nested-proof")]
#[test]
fn proc_anchor_allows_neither_listing_nor_opening_another_directory() {
    let maps = example_maps();
    let programs: HashMap<_, _> = kernel::programs(&Types::example(), &maps)
        .map(|(name, code)| (name, code.unwrap()))
        .collect();
    let mut m = Machine::default();
    let (file, root, child) = (0x1000, 0x1100, 0x1200);
    m.put(maps.groups.number() as u64, 123, &[1]);
    m.node(root, root, libc::S_IFDIR, 2);
    m.node(child, root, libc::S_IFDIR, 2);
    for tid in [26, 27] {
        m.put(
            maps.rules.number() as u64,
            root + 32,
            &[(tid << 32) | mapping::PROC as u64],
        );
        for node in [root, child] {
            m.words.extend([
                (file, node + 32),
                (file + 8, node),
                (file + 16, 1),
                (file + 24, libc::O_DIRECTORY as u64),
            ]);
            for hook in ["file_open", "file_post_open"] {
                assert_eq!(
                    m.run(&maps, &programs[hook], &[file]),
                    tid == 27 && node == root
                );
            }
            assert!(!m.run(
                &maps,
                &programs["file_permission"],
                &[file, libc::R_OK as u64]
            ));
            m.words.insert(file + 24, 0);
            assert!(!m.run(&maps, &programs["file_open"], &[file]));
        }
    }
}

#[cfg(feature = "nested-proof")]
#[test]
fn isolated_directory_anchor_never_opens_files_or_survives_withdrawal() {
    let maps = example_maps();
    let programs: HashMap<_, _> = kernel::programs(&Types::example(), &maps)
        .map(|(name, code)| (name, code.unwrap()))
        .collect();
    let mut m = Machine::default();
    let (file, root, status) = (0x1000, 0x1100, 0x1200);
    m.put(maps.groups.number() as u64, 123, &[1]);
    m.node(root, root, libc::S_IFDIR, 2);
    m.node(status, root, libc::S_IFREG, 1);
    let rule = (27_u64 << 32) | mapping::PROC as u64;
    for grant in [0, rule, 0] {
        m.put(maps.rules.number() as u64, root + 32, &[grant]);
        for node in [root, status] {
            for flags in [
                0,
                libc::O_DIRECTORY,
                libc::O_DIRECTORY | libc::O_RDWR,
                libc::O_DIRECTORY | libc::O_TRUNC,
            ] {
                m.words.extend([
                    (file, node + 32),
                    (file + 8, node),
                    (file + 16, 1),
                    (file + 24, flags as u64),
                ]);
                for hook in ["file_open", "file_post_open"] {
                    assert_eq!(
                        m.run(&maps, &programs[hook], &[file]),
                        grant == rule && node == root && flags == libc::O_DIRECTORY
                    );
                }
                assert!(!m.run(
                    &maps,
                    &programs["file_permission"],
                    &[file, libc::R_OK as u64]
                ));
            }
        }
    }
}

#[test]
fn only_the_pinned_build_listener_and_wayland_control_socket() {
    use std::os::unix::net::{UnixDatagram, UnixListener, UnixStream};
    let address = std::os::unix::net::SocketAddr::from_abstract_name(
        format!("doma-channel-{}", std::process::id()).as_bytes(),
    )
    .unwrap();
    use std::os::linux::net::SocketAddrExt;
    let listener = UnixListener::bind_addr(&address).unwrap();
    let cookie = stream(listener.as_fd(), true).unwrap();
    assert_eq!(
        stream(listener.try_clone().unwrap().as_fd(), true).unwrap(),
        cookie
    );
    assert!(stream(listener.as_fd(), false).is_err());
    let client = UnixStream::connect_addr(&address).unwrap();
    assert!(stream(client.as_fd(), true).is_err());
    assert!(stream(UnixDatagram::unbound().unwrap().as_fd(), false).is_err());
    let display = stream(client.as_fd(), false).unwrap();
    assert_ne!(display, cookie);
    let maps = example_maps();
    let programs: HashMap<_, _> = kernel::programs(&Types::example(), &maps)
        .map(|(name, code)| (name, code.unwrap()))
        .collect();
    let mut m = Machine::default();
    let run = |m: &mut Machine, hook: &str, args: &[u64]| m.run(&maps, &programs[hook], args);
    let (socket, peer, local, msg) = (0x1000, 0x1100, 0x1200, 0x1300);
    let channel = maps.channels.number() as u64;
    m.put(channel, 123, &[cookie, 0, 0, 0]);
    m.words.extend([
        (socket, local),
        (local + 8, libc::AF_UNIX as u64),
        (peer, cookie),
    ]);
    assert!(run(&mut m, "socket_create", &[libc::AF_UNIX as u64, 1]));
    assert!(!run(&mut m, "socket_create", &[libc::AF_UNIX as u64, 2]));
    assert!(!run(&mut m, "socket_create", &[libc::AF_UNIX as u64, 5]));
    assert!(!run(&mut m, "socket_bind", &[socket]));
    assert!(run(&mut m, "unix_stream_connect", &[local, peer]));
    assert!(!run(&mut m, "unix_stream_connect", &[local, peer, 0, 1]));
    m.words.insert(peer, cookie + 1);
    assert!(!run(&mut m, "unix_stream_connect", &[local, peer]));
    m.put(channel, 123, &[cookie, display, 0, 0]);
    assert!(!run(&mut m, "unix_stream_connect", &[local, peer]));
    for hook in ["socket_sendmsg", "socket_recvmsg"] {
        m.words.extend([(local, 0), (msg, 0)]);
        assert!(run(&mut m, hook, &[socket, msg]));
        m.words.insert(msg, 16);
        assert!(!run(&mut m, hook, &[socket, msg]));
        m.words.insert(local, display);
        assert!(run(&mut m, hook, &[socket, msg]));
    }
    assert!(run(&mut m, "unix_stream_connect", &[local, peer]));

    // A package without a build service must not turn a zero peer cookie
    // into an exception. Reusing the display fd cannot transfer a descriptor.
    for service in [0, cookie] {
        m.put(channel, 123, &[service, display, 1, 0]);
        m.words.extend([(local, 0), (peer, 0), (msg, 16)]);
        let unix = libc::AF_UNIX as u64;
        assert!(run(&mut m, "socket_create", &[unix, 5, 0]));
        assert!(!run(&mut m, "socket_create", &[unix, 5, 1]));
        assert!(!run(&mut m, "socket_create", &[unix, 2, 0]));
        assert_eq!(run(&mut m, "socket_create", &[unix, 1, 0]), service != 0);
        assert!(!run(&mut m, "socket_bind", &[socket]));
        assert!(!run(&mut m, "unix_stream_connect", &[local, peer]));
        assert!(!run(&mut m, "socket_sendmsg", &[socket, msg]));
        assert!(!run(&mut m, "socket_recvmsg", &[socket, msg]));
        m.words.insert(peer, cookie);
        assert_eq!(
            run(&mut m, "unix_stream_connect", &[local, peer]),
            service != 0
        );
        m.words.extend([(local, display), (peer, 0)]);
        assert!(run(&mut m, "unix_stream_connect", &[local, peer]));
    }
}

#[test]
fn the_ssh_agent_and_build_listener_are_independent() {
    let maps = example_maps();
    let programs: HashMap<_, _> = kernel::programs(&Types::example(), &maps)
        .map(|(name, code)| (name, code.unwrap()))
        .collect();
    let mut m = Machine::default();
    let run = |m: &mut Machine, hook: &str, args: &[u64]| m.run(&maps, &programs[hook], args);
    let (socket, peer, local, msg) = (0x1000, 0x1100, 0x1200, 0x1300);
    m.words.extend([(socket, local), (msg, 16)]);
    // A shared low word must not authorize either of the other listeners.
    let (cargo, agent, relay, secret) = (0x100000001, 0x200000001, 0x300000001, 0x400000001);
    for (build, ssh, capture) in [
        (cargo, 0, 0),
        (0, agent, 0),
        (cargo, agent, 0),
        (0, 0, relay),
        (cargo, agent, relay),
    ] {
        m.put(
            maps.channels.number() as u64,
            123,
            &[build, 0, 0, ssh, capture],
        );
        assert!(run(&mut m, "socket_create", &[libc::AF_UNIX as u64, 1]));
        assert!(!run(&mut m, "socket_create", &[libc::AF_UNIX as u64, 5]));
        for cookie in [0, cargo, agent, relay, secret] {
            m.words.insert(peer, cookie);
            assert_eq!(
                run(&mut m, "unix_stream_connect", &[local, peer]),
                cookie != 0 && [build, ssh, capture].contains(&cookie)
            );
        }
        assert!(!run(&mut m, "socket_sendmsg", &[socket, msg]));
        assert!(!run(&mut m, "socket_recvmsg", &[socket, msg]));
    }
}

#[cfg(feature = "nested-proof")]
#[test]
fn isolated_child_can_only_read_its_pinned_null_input_during_setup() {
    let maps = example_maps();
    let programs: HashMap<_, _> = kernel::programs(&Types::example(), &maps)
        .map(|(name, code)| (name, code.unwrap()))
        .collect();
    let mut m = Machine::default();
    let (file, node) = (0x1000, 0x1100);
    let inode = node + 32;
    m.put(maps.groups.number() as u64, 123, &[0]);
    m.node(node, node, libc::S_IFCHR, 1);
    m.words.extend([
        (file, inode),
        (file + 8, node),
        (file + 16, 1),
        (file + 24, 0),
    ]);
    let table = maps.rules.number() as u64;
    let tag = |tid: u64| (tid << 32) | mapping::INPUT as u64;
    m.put(table, inode + 8, &[tag(27)]);
    assert!(!m.run(&maps, &programs["file_open"], &[file]));
    for tid in [26, 27] {
        m.put(table, inode, &[tag(tid)]);
        for hook in ["file_open", "file_post_open", "file_permission"] {
            let args: &[u64] = if hook == "file_permission" {
                &[file, 4]
            } else {
                &[file]
            };
            assert_eq!(m.run(&maps, &programs[hook], args), tid == 27);
        }
        assert!(!m.run(&maps, &programs["file_permission"], &[file, 2]));
    }
    for mode in [0, 2, 3] {
        m.words.insert(file + 16, mode);
        assert!(!m.run(&maps, &programs["file_open"], &[file]));
    }
    m.words.insert(file + 16, 1);
    for flag in [libc::O_APPEND, libc::O_TRUNC, libc::O_RDWR, libc::O_WRONLY] {
        m.words.insert(file + 24, flag as u64);
        assert!(!m.run(&maps, &programs["file_open"], &[file]));
    }
    m.words.insert(file + 24, 0);
    for hook in ["file_receive", "mmap_file", "file_truncate", "file_ioctl"] {
        assert!(!m.run(&maps, &programs[hook], &[file]));
    }
    m.entries.remove(&(table, inode));
    assert!(!m.run(&maps, &programs["file_permission"], &[file, 4]));
}

#[cfg(feature = "push-proof")]
#[test]
fn only_the_pinned_sink_and_sockfs_streams_get_ordinary_io() {
    let maps = example_maps();
    let programs: HashMap<_, _> = kernel::programs(&Types::example(), &maps)
        .map(|(name, code)| (name, code.unwrap()))
        .collect();
    let mut m = Machine::default();
    let run = |m: &mut Machine, hook: &str, args: &[u64]| m.run(&maps, &programs[hook], args);
    let (file, node, other, sockfs) = (0x1000, 0x1100, 0x1200, 0x1300);
    let inode = node + 32;
    m.put(maps.groups.number() as u64, 123, &[0]);
    m.node(node, node, libc::S_IFCHR, 1);
    m.words
        .extend([(file, inode), (file + 8, node), (file + 16, 3)]);
    m.put(maps.rules.number() as u64, other, &[NULL as u64]);
    assert!(!run(&mut m, "file_open", &[file]));
    m.put(maps.rules.number() as u64, inode, &[NULL as u64]);
    assert!(run(&mut m, "file_open", &[file]));
    assert!(!run(&mut m, "file_open", &[file, 1]));
    assert!(run(&mut m, "file_post_open", &[file]));
    assert!(run(&mut m, "file_permission", &[file, 2]));
    for hook in ["file_receive", "mmap_file", "file_truncate", "file_ioctl"] {
        assert!(!run(&mut m, hook, &[file]));
    }
    m.entries.remove(&(maps.rules.number() as u64, inode));
    m.node(node, node, libc::S_IFSOCK, 1);
    m.words.insert(inode + 16, sockfs);
    assert!(!run(&mut m, "file_permission", &[file, 2]));
    m.put(maps.sockfs.number() as u64, 123, &[sockfs]);
    for access in [2, 4] {
        assert!(run(&mut m, "file_permission", &[file, access]));
        assert!(!run(&mut m, "file_permission", &[file, access, 1]));
    }
    assert!(!run(&mut m, "file_receive", &[file]));
    assert!(!run(&mut m, "file_open", &[file]));
    m.words.insert(inode + 16, other);
    assert!(!run(&mut m, "file_permission", &[file, 2]));
}

#[test]
fn actual_programs_refuse_crossing_boundaries_and_unanswered_opens() {
    let mut machine = Machine::default();
    let maps = example_maps();
    let programs: HashMap<_, _> = kernel::programs(&Types::example(), &maps)
        .map(|(name, code)| (name, code.unwrap()))
        .collect();
    let table = |map: &Table| map.number() as u64;
    let run =
        |machine: &mut Machine, hook: &str, args: &[u64]| machine.run(&maps, &programs[hook], args);
    let (root, work, other, ask, read, note, private, question, file) = (
        0x1000, 0x1100, 0x1200, 0x1300, 0x1400, 0x1500, 0x1600, 0x1700, 0x1800,
    );
    for folder in [root, work, other, ask, read] {
        machine.node(folder, root, libc::S_IFDIR, 2);
    }
    machine.node(note, work, libc::S_IFREG, 1);
    machine.node(private, other, libc::S_IFREG, 1);
    machine.node(question, ask, libc::S_IFREG, 1);
    machine.put(table(&maps.groups), 123, &[0]);
    for (folder, rule) in [(work, READ | CHANGE), (ask, ASK), (read, READ)] {
        machine.put(table(&maps.rules), folder + 32, &[rule as u64]);
    }
    let open = |machine: &mut Machine, at, mode| {
        machine
            .words
            .extend([(file, at + 32), (file + 8, at), (file + 16, mode)]);
        run(machine, "file_open", &[file])
    };
    assert!(open(&mut machine, note, 3));
    assert!(open(&mut machine, read, 1));
    assert!(!open(&mut machine, read, 3));
    assert!(!open(&mut machine, other, 1));
    assert!(!open(&mut machine, private, 1));
    let bprm = 0x1900;
    machine.words.insert(bprm, file);
    assert!(!run(&mut machine, "bprm_check_security", &[bprm]));
    machine.put(table(&maps.rules), other + 32, &[(READ | STORE) as u64]);
    machine.node(private, other, libc::S_IFREG, 2);
    assert!(open(&mut machine, private, 1));
    assert!(!open(&mut machine, private, 3));
    assert!(!run(&mut machine, "bprm_check_security", &[bprm]));
    machine.put(
        table(&maps.rules),
        private + 32,
        &[(READ | STORE | EXECUTE) as u64],
    );
    assert!(run(&mut machine, "bprm_check_security", &[bprm]));
    assert!(!run(&mut machine, "bprm_check_security", &[bprm, 1]));
    machine.put(
        table(&maps.rules),
        private + 32,
        &[(READ | STORE | EXECUTE_ONCE) as u64],
    );
    assert!(run(&mut machine, "bprm_check_security", &[bprm]));
    assert!(!run(&mut machine, "bprm_check_security", &[bprm]));
    assert!(open(&mut machine, note, 1));
    assert!(!run(&mut machine, "bprm_check_security", &[bprm]));
    assert!(!run(&mut machine, "inode_rename", &[0, note, 0, private]));
    assert!(!run(&mut machine, "inode_rename", &[0, private, 0, note]));
    assert!(run(&mut machine, "inode_rename", &[0, note, 0, note]));
    for (kind, links) in [(libc::S_IFCHR, 1), (libc::S_IFREG, 2)] {
        machine.node(note, work, kind, links);
        assert!(!open(&mut machine, note, 1));
    }
    assert!(!open(&mut machine, question, 3));
    assert!(open(&mut machine, question, 1));
    assert!(!run(&mut machine, "file_post_open", &[file, 0]));
    assert!(!run(&mut machine, "file_permission", &[file, 4]));
    machine.put(table(&maps.answers), 27, &[machine.time]);
    // A late answer to the failed operation cannot open the same file again.
    assert!(open(&mut machine, question, 1));
    assert!(!run(&mut machine, "file_post_open", &[file, 0]));
    machine.put(table(&maps.answers), 27, &[machine.time]);
    assert!(run(&mut machine, "file_post_open", &[file, 0]));
    assert!(run(&mut machine, "file_permission", &[file, 4]));
    assert!(run(&mut machine, "file_free_security", &[file]));
    assert!(!run(&mut machine, "file_permission", &[file, 4]));
}

#[test]
fn a_graphical_capture_client_cannot_swap_services_or_write_the_keymap() {
    let maps = example_maps();
    let programs: HashMap<_, _> = kernel::programs(&Types::example(), &maps)
        .map(|(name, code)| (name, code.unwrap()))
        .collect();
    let run = |m: &mut Machine, hook: &str, args: &[u64]| m.run(&maps, &programs[hook], args);
    let mut m = Machine::default();
    let (sound, display, shmem, pipefs, event) = (111, 112, 222, 223, 333);
    let (daemon, compositor) = (444, 445);
    let (native_fd, display_fd) = (7, 9);
    m.put(maps.groups.number() as u64, 123, &[pipefs]);
    m.put(maps.channels.number() as u64, 123, &[0, display, 0, 0, 42]);
    m.put(
        maps.media.number() as u64,
        123,
        &[sound, shmem, event, native_fd, display_fd],
    );
    m.put(maps.daemon.number() as u64, daemon, &[123]);
    m.put(maps.compositor.number() as u64, compositor, &[shmem]);
    let (socket, sk, msg, area) = (0x1000, 0x2000, 0x3000, 0x4000);
    let (keymap, buffer, wake, writer) = (0x5000, 0x6000, 0x7000, 0x8000);
    m.words.extend([
        (socket, sk),
        (msg, 16),
        (area, keymap),
        (wake + 32, daemon),
        (wake + 40, event),
    ]);
    for (file, cred, seals) in [(keymap, compositor, 15), (buffer, daemon, 7)] {
        let inode = file + 128;
        m.words.extend([
            (file, inode),
            (file + 16, 3),
            (file + 32, cred),
            (inode - 8, seals),
            (inode, libc::S_IFREG as u64),
            (inode + 16, shmem),
        ]);
    }
    m.words.extend([
        (writer, writer + 128),
        (writer + 16, 2),
        (writer + 128, libc::S_IFIFO as u64),
        (writer + 144, pipefs),
    ]);
    for fd in [native_fd, display_fd, 0, 8] {
        m.words.insert(0x9008, fd);
        for cookie in [sound, display, 0, 42] {
            m.words.insert(sk, cookie);
            m.words.insert(0x9000, libc::SYS_sendmsg as u64);
            assert_eq!(
                run(&mut m, "socket_sendmsg", &[socket, msg]),
                fd == display_fd && cookie == display
            );
            assert!(!run(&mut m, "file_receive", &[wake]));
            m.words.insert(0x9000, libc::SYS_recvmsg as u64);
            assert_eq!(
                run(&mut m, "socket_recvmsg", &[socket, msg]),
                fd == native_fd && cookie == sound || fd == display_fd && cookie == display
            );
        }
        for file in [keymap, writer] {
            assert_eq!(run(&mut m, "file_receive", &[file]), fd == display_fd);
        }
        for file in [buffer, wake] {
            assert_eq!(run(&mut m, "file_receive", &[file]), fd == native_fd);
        }
    }
    assert!(run(&mut m, "mmap_file", &[keymap, 1, 1, 2]));
    assert!(!run(&mut m, "mmap_file", &[keymap, 3, 3, 1]));
    assert!(!run(&mut m, "file_mprotect", &[area, 3, 3]));
    assert!(!run(&mut m, "file_truncate", &[keymap]));
    assert!(run(&mut m, "mmap_file", &[buffer, 3, 3, 1]));
}

#[test]
fn the_compositors_private_keyboard_map_is_read_only_until_the_last_close() {
    let maps = example_maps();
    let programs: HashMap<_, _> = kernel::programs(&Types::example(), &maps)
        .map(|(name, code)| (name, code.unwrap()))
        .collect();
    let run = |m: &mut Machine, hook: &str, args: &[u64]| m.run(&maps, &programs[hook], args);
    let mut m = Machine::default();
    let (file, node, parent, area, cred) = (0x1000, 0x2000, 0x3000, 0x4000, 0x5000);
    let (shmem, tmpfs, runtime, pipefs) = (0x6000, 0x7000, 0x8000, 0xa000);
    let inode = node + 32;
    m.node(node, parent, libc::S_IFREG | 0o600, 0);
    m.node(parent, parent, libc::S_IFDIR | 0o700, 2);
    m.words.extend([
        (file, inode),
        (file + 8, node),
        (file + 16, 3),
        (file + 24, (libc::O_TMPFILE | libc::O_RDWR) as u64),
        (file + 32, cred),
        (inode + 16, tmpfs),
        (area, file),
    ]);
    m.put(maps.groups.number() as u64, 123, &[pipefs]);
    m.put(maps.compositor.number() as u64, cred, &[shmem]);
    m.put(maps.keymap_dir.number() as u64, parent + 32, &[tmpfs]);
    assert!(!run(&mut m, "file_receive", &[file]));
    m.put(maps.pixels.number() as u64, 123, &[shmem, runtime]);
    for (at, wrong) in [
        (file + 16, 1),
        (file + 24, libc::O_RDWR as u64),
        (file + 24, libc::O_TMPFILE as u64),
        (file + 32, cred + 1),
        (inode, (libc::S_IFREG | 0o100) as u64),
        (inode, libc::S_IFCHR as u64),
        (inode + 8, 1),
        (inode + 16, shmem), // Even a matching parent cannot replace memfd seals.
        (inode + 16, runtime),
        (node + 16, node),
    ] {
        let before = m.words.insert(at, wrong).unwrap();
        assert!(!run(&mut m, "file_receive", &[file]));
        m.words.insert(at, before);
    }
    assert!(!run(&mut m, "file_permission", &[file, 4]));
    assert!(run(&mut m, "file_receive", &[file]));
    assert!(run(&mut m, "file_permission", &[file, 4]));
    assert!(!run(&mut m, "file_permission", &[file, 2]));
    assert!(!run(&mut m, "file_truncate", &[file]));
    for flags in [libc::MAP_SHARED, libc::MAP_PRIVATE] {
        assert!(run(&mut m, "mmap_file", &[file, 1, 1, flags as u64]));
        for protection in [3, 5] {
            assert!(!run(
                &mut m,
                "mmap_file",
                &[file, protection, protection, flags as u64]
            ));
            assert!(!run(
                &mut m,
                "file_mprotect",
                &[area, protection, protection]
            ));
        }
    }
    assert!(run(&mut m, "file_mprotect", &[area, 1, 1]));
    assert!(run(&mut m, "file_free_security", &[file]));
    assert!(!run(&mut m, "file_permission", &[file, 4]));
    assert!(!run(&mut m, "mmap_file", &[file, 1, 1, 1]));
    assert!(run(&mut m, "inode_free_security", &[parent + 32]));
    assert!(!run(&mut m, "file_receive", &[file]));
}

#[test]
fn only_the_verified_displays_sealed_maps_and_clipboard_writers_arrive() {
    let mut machine = Machine::default();
    let maps = example_maps();
    let programs: HashMap<_, _> = kernel::programs(&Types::example(), &maps)
        .map(|(name, code)| (name, code.unwrap()))
        .collect();
    let run =
        |machine: &mut Machine, hook: &str, args: &[u64]| machine.run(&maps, &programs[hook], args);
    let table = |map: &Table| map.number() as u64;
    let (file, node, peer, cred, shmem, pipefs, vma) =
        (0x1000, 0x1100, 0x1200, 0x1300, 0x1400, 0x1500, 0x1600);
    machine.node(node, node, libc::S_IFREG, 0);
    let inode = node + 32;
    machine.words.extend([
        (file, inode),
        (file + 8, node),
        (file + 16, 3),
        (file + 32, cred),
        (peer, cred),
        (inode + 16, shmem),
        (inode - 8, 15),
        (vma, file),
    ]);
    machine.put(table(&maps.groups), 123, &[0]);
    machine.put(table(&maps.inspect), (55 << 32) | 27, &[1, shmem]);
    assert!(!run(&mut machine, "task_getpgid", &[peer, 1]));
    assert!(run(&mut machine, "task_getpgid", &[peer]));
    assert!(!run(&mut machine, "file_receive", &[file]));
    machine.put(table(&maps.groups), 123, &[pipefs]);
    machine.put(table(&maps.pixels), 123, &[shmem, 0x1600]);
    for (at, wrong) in [
        (file + 32, cred + 1),
        (file + 16, 1),
        (inode + 16, shmem + 1),
        (inode + 8, 1),
        (inode, libc::S_IFCHR as u64),
        (inode, libc::S_IFSOCK as u64),
        (inode - 8, 14),
        (inode - 8, 13),
        (inode - 8, 11),
        (inode - 8, 7),
    ] {
        let before = machine.words.insert(at, wrong).unwrap();
        assert!(!run(&mut machine, "file_receive", &[file]));
        machine.words.insert(at, before);
    }
    assert!(!run(&mut machine, "file_receive", &[file, 1]));
    assert!(!run(&mut machine, "file_permission", &[file, 4]));
    assert!(run(&mut machine, "file_receive", &[file]));
    assert!(run(&mut machine, "file_permission", &[file, 4]));
    assert!(!run(&mut machine, "file_permission", &[file, 4, 1]));
    assert!(!run(&mut machine, "file_permission", &[file, 2]));
    assert!(!run(&mut machine, "file_truncate", &[file]));
    assert!(run(&mut machine, "mmap_file", &[file, 1, 1, 2]));
    for (prot, flags) in [(1, 1), (3, 2), (5, 2)] {
        assert!(!run(&mut machine, "mmap_file", &[file, prot, prot, flags]));
    }
    assert!(!run(&mut machine, "file_mprotect", &[vma, 3, 3]));
    assert!(!run(&mut machine, "file_mprotect", &[vma, 5, 5]));
    assert!(run(&mut machine, "file_free_security", &[file]));
    assert!(!run(&mut machine, "file_permission", &[file, 4]));
    assert!(run(&mut machine, "cred_free", &[cred]));
    assert!(!run(&mut machine, "file_receive", &[file]));

    machine.words.insert(inode, libc::S_IFIFO as u64);
    machine.words.insert(file + 16, 2);
    assert!(!run(&mut machine, "file_receive", &[file]));
    assert!(!run(&mut machine, "file_permission", &[file, 2]));
    machine.words.insert(inode + 16, pipefs);
    assert!(run(&mut machine, "file_receive", &[file]));
    assert!(run(&mut machine, "file_permission", &[file, 2]));
    assert!(!run(&mut machine, "file_permission", &[file, 4]));
    machine.words.insert(file + 16, 1);
    assert!(!run(&mut machine, "file_receive", &[file]));
    assert!(run(&mut machine, "file_permission", &[file, 4]));
    machine.put(table(&maps.groups), 123, &[0]);
    assert!(!run(&mut machine, "file_permission", &[file, 4]));
    machine.words.insert(file + 16, 2);
    assert!(!run(&mut machine, "file_receive", &[file]));
}
