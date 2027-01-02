//! Which calls a thread may still make (seccomp).

use seccompiler::{
    BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
    SeccompRule,
};
use std::{collections::BTreeMap, io};

/// What everybody needs who works with what is open already.
const WORK: &[libc::c_long] = &[
    // What is open.
    libc::SYS_read,
    libc::SYS_write,
    libc::SYS_writev,
    libc::SYS_close,
    libc::SYS_lseek,
    // Memory.
    libc::SYS_mmap,
    libc::SYS_munmap,
    libc::SYS_mremap,
    libc::SYS_mprotect,
    libc::SYS_madvise,
    libc::SYS_brk,
    // Threads of its own. `clone` has a condition below, and `clone3` always fails, so that `clone` is used.
    libc::SYS_clone3,
    libc::SYS_futex,
    libc::SYS_sched_yield,
    libc::SYS_sched_getaffinity,
    libc::SYS_set_robust_list,
    libc::SYS_rseq,
    libc::SYS_gettid,
    // Ending, also with a panic. `tgkill` has a condition below.
    libc::SYS_getpid,
    libc::SYS_sigaltstack,
    libc::SYS_rt_sigreturn,
    libc::SYS_rt_sigprocmask,
    libc::SYS_rt_sigaction,
    libc::SYS_exit,
    libc::SYS_exit_group,
    libc::SYS_getrandom,
    // On some computers, the time is a question to the kernel.
    libc::SYS_clock_gettime,
];

/// One more call that a program keeps.
#[derive(Debug, Clone, Copy)]
pub enum Call {
    Any(libc::c_long),
    /// Only if the argument with this number is this one.
    With(libc::c_long, u8, u32),
    /// All three integer arguments must match in the same rule.
    FirstThree(libc::c_long, [u32; 3]),
    /// One setsockopt level, option name and integer length in the same rule.
    SetSocketInt {
        level: libc::c_int,
        name: libc::c_int,
    },
    /// Only without the argument with this number, which is the address of something in memory. A filter can't look there.
    Without(libc::c_long, u8),
}

type Rules = BTreeMap<libc::c_long, Vec<SeccompRule>>;

fn integer_arguments(arguments: [(u8, u32); 3]) -> io::Result<SeccompRule> {
    let conditions = arguments
        .into_iter()
        .map(|(i, value)| {
            SeccompCondition::new(
                i,
                SeccompCmpArgLen::Dword,
                SeccompCmpOp::Eq,
                u64::from(value),
            )
        })
        .collect::<Result<Vec<_>, _>>()
        .map_err(io::Error::other)?;
    SeccompRule::new(conditions).map_err(io::Error::other)
}

fn rule(
    argument: u8,
    length: SeccompCmpArgLen,
    is: SeccompCmpOp,
    value: u64,
) -> io::Result<SeccompRule> {
    let one = SeccompCondition::new(argument, length, is, value);
    let rule = one.and_then(|one| SeccompRule::new(vec![one]));
    rule.map_err(io::Error::other)
}

/// From now on, this thread can use its memory and what is open, make threads and end. Beside that, only these calls work, and
/// everything else fails: other files, the network, other programs.
pub fn only(more: &[Call]) -> io::Result<()> {
    let rules = allowed(more, false)?;
    seccompiler::apply_filter(&missing_clone3()?).map_err(io::Error::other)?;
    apply(rules, refused(), SeccompAction::Allow)
}

fn missing_clone3() -> io::Result<BpfProgram> {
    // What `clone3` should do is in memory. The C library asks for `clone` if there is none.
    let clone3 = BTreeMap::from([(libc::SYS_clone3, Vec::new())]);
    let missing = SeccompAction::Errno(libc::ENOSYS as u32);
    compile(clone3, SeccompAction::Allow, missing)
}

/// Compile in the launcher, before a fork-like clone from a threaded
/// process. Do not bake the launcher's PID into a child's signal rights.
pub struct ChildCalls {
    missing: Vec<BpfProgram>,
    filter: BpfProgram,
}

impl ChildCalls {
    const GLIBC_FORK: i32 = libc::CLONE_CHILD_SETTID | libc::CLONE_CHILD_CLEARTID | libc::SIGCHLD;

    pub fn prepare(more: &[Call]) -> io::Result<Self> {
        let rules = allowed(more, true)?;
        Ok(Self {
            missing: Vec::new(),
            filter: compile(rules, refused(), SeccompAction::Allow)?,
        })
    }

    /// The glibc pthread flags, with no exit signal or namespace changes.
    /// Replace any other clone rules. Check the entire flags word.
    pub fn threads_only(more: &[Call]) -> io::Result<Self> {
        Self::threads(more, &[])
    }

    /// A display client can use pthreads and the launcher's bare fork.
    /// Only Git also needs glibc's child TID flags.
    pub fn threads_and_bare_fork(more: &[Call]) -> io::Result<Self> {
        Self::threads(more, &[libc::SIGCHLD])
    }

    /// Wayland can size a shared buffer with ftruncate when plain
    /// posix_fallocate fails with EINVAL. EOPNOTSUPP would make glibc
    /// emulate allocation by writing to the file instead.
    pub fn display_buffers(more: &[Call]) -> io::Result<Self> {
        let mut rules = allowed(more, true)?;
        let exact = |value| rule(1, SeccompCmpArgLen::Qword, SeccompCmpOp::Eq, value);
        // Delegate just mode zero to an earlier, unconditional denial.
        // All other modes still get EPERM from the final filter.
        rules.insert(libc::SYS_fallocate, vec![exact(0)?]);
        // GTK 3 tries an executable-capable memfd first. Refuse it with
        // ENOSYS so GTK uses shm_open on the private noexec mount.
        let cloexec = u64::from(libc::MFD_CLOEXEC);
        rules
            .entry(libc::SYS_memfd_create)
            .or_default()
            .push(exact(cloexec)?);
        let mut child = Self::thread_filter(rules, &[libc::SIGCHLD], false)?;
        child.missing.push(compile(
            BTreeMap::from([(libc::SYS_memfd_create, vec![exact(cloexec)?])]),
            SeccompAction::Allow,
            SeccompAction::Errno(libc::ENOSYS as u32),
        )?);
        child.missing.push(compile(
            BTreeMap::from([(libc::SYS_fallocate, Vec::new())]),
            SeccompAction::Allow,
            SeccompAction::Errno(libc::EINVAL as u32),
        )?);
        Ok(child)
    }

    /// Git starts SSH and a thread to read the server's progress messages.
    /// Allow only a fork with SIGCHLD, with or without glibc's child TID.
    pub fn threads_and_fork(more: &[Call]) -> io::Result<Self> {
        Self::threads(more, &[libc::SIGCHLD, Self::GLIBC_FORK])
    }

    /// Only the checks with a pinned, one-use BPF grant in the disposable guest.
    #[cfg(feature = "nested-proof")]
    pub fn nested_guest(more: &[Call], signed: bool) -> io::Result<Self> {
        let probe = libc::CLONE_NEWUSER | libc::SIGCHLD;
        if signed {
            Self::threads(more, &[probe, Self::GLIBC_FORK])
        } else {
            // Only the verified, single-purpose map fixture. The kernel
            // restricts capset to this task. The second namespace also
            // requires a one-use BPF grant after the capability drop.
            let mut rules = more.to_vec();
            rules.push(Call::Any(libc::SYS_capset));
            Self::thread_rules(&rules, &[probe], true)
        }
    }

    /// Only for the sealed image under an additional seccomp listener.
    /// The listener authenticates the caller of each extra syscall.
    #[cfg(feature = "nested-proof")]
    pub fn signed_map_probe(more: &[Call]) -> io::Result<Self> {
        let mut rules = more.to_vec();
        rules.push(Call::Any(libc::SYS_capset));
        rules.push(Call::Any(libc::SYS_capget));
        // A separate, inherited notification filter stops every duplicate
        // and prctl for the broker to verify the task, arguments and source.
        rules.push(Call::Any(libc::SYS_dup));
        rules.push(Call::Any(libc::SYS_dup2));
        rules.push(Call::FirstThree(
            libc::SYS_prctl,
            [libc::PR_SET_NO_NEW_PRIVS as u32, 1, 0],
        ));
        Self::thread_rules(
            &rules,
            &[
                libc::CLONE_NEWUSER | libc::SIGCHLD,
                libc::CLONE_NEWUSER | libc::CLONE_NEWPID | libc::CLONE_NEWNET | libc::SIGCHLD,
                Self::GLIBC_FORK,
            ],
            true,
        )
    }

    fn threads(more: &[Call], extra: &[i32]) -> io::Result<Self> {
        Self::thread_rules(more, extra, false)
    }

    fn thread_rules(more: &[Call], extra: &[i32], map_probe: bool) -> io::Result<Self> {
        Self::thread_filter(allowed(more, true)?, extra, map_probe)
    }

    fn thread_filter(mut rules: Rules, extra: &[i32], map_probe: bool) -> io::Result<Self> {
        let flags = libc::CLONE_VM
            | libc::CLONE_FS
            | libc::CLONE_FILES
            | libc::CLONE_SIGHAND
            | libc::CLONE_THREAD
            | libc::CLONE_SYSVSEM
            | libc::CLONE_SETTLS
            | libc::CLONE_PARENT_SETTID
            | libc::CLONE_CHILD_CLEARTID;
        let exact = |flags| rule(0, SeccompCmpArgLen::Qword, SeccompCmpOp::Eq, flags as u64);
        if map_probe {
            rules.insert(libc::SYS_unshare, vec![exact(libc::CLONE_NEWUSER)?]);
        }
        let mut clones = vec![exact(flags)?];
        for &other in extra {
            clones.push(exact(other)?);
        }
        rules.insert(libc::SYS_clone, clones);
        // The first filter always refuses clone3. Let its ENOSYS reach
        // libc instead of overriding it with this filter's default EPERM.
        rules.insert(libc::SYS_clone3, Vec::new());
        Ok(Self {
            missing: vec![missing_clone3()?],
            filter: compile(rules, refused(), SeccompAction::Allow)?,
        })
    }

    /// Only prctl and seccomp. On failure the child must _exit immediately.
    pub fn install(&self) -> bool {
        self.missing
            .iter()
            .all(|first| seccompiler::apply_filter(first).is_ok())
            && seccompiler::apply_filter(&self.filter).is_ok()
    }
}

fn allowed(more: &[Call], child: bool) -> io::Result<Rules> {
    use SeccompCmpArgLen::{Dword, Qword};
    use SeccompCmpOp::{Eq, MaskedEq};
    let mut rules: Rules = WORK.iter().map(|call| (*call, Vec::new())).collect();
    if child {
        // Only an explicitly listed clone is available after fork.
        rules.remove(&libc::SYS_clone3);
    } else {
        // A new thread, never a new process.
        let thread = libc::CLONE_THREAD as u64;
        rules.insert(
            libc::SYS_clone,
            vec![rule(0, Dword, MaskedEq(thread), thread)?],
        );
        // A signal to itself, never to another program.
        let own = u64::from(std::process::id());
        rules.insert(libc::SYS_tgkill, vec![rule(0, Dword, Eq, own)?]);
    }
    for call in more {
        let (call, rule) = match *call {
            Call::Any(call) => {
                rules.insert(call, Vec::new());
                continue;
            }
            // The kernel reads no more than the lower half of a number.
            Call::With(call, argument, value) => {
                (call, rule(argument, Dword, Eq, u64::from(value))?)
            }
            Call::FirstThree(call, [a, b, c]) => {
                (call, integer_arguments([(0, a), (1, b), (2, c)])?)
            }
            Call::SetSocketInt { level, name } => (
                libc::SYS_setsockopt,
                integer_arguments([
                    (1, level as u32),
                    (2, name as u32),
                    (4, size_of::<libc::c_int>() as u32),
                ])?,
            ),
            Call::Without(call, argument) => (call, rule(argument, Qword, Eq, 0)?),
        };
        rules.entry(call).or_default().push(rule);
    }
    Ok(rules)
}

/// From now on, this thread has only the sockets of this computer, and nothing it starts has others. With `starts`, it may start
/// programs.
pub(crate) fn no_internet(starts: bool) -> io::Result<()> {
    let local = libc::AF_UNIX as u64;
    let others = rule(0, SeccompCmpArgLen::Dword, SeccompCmpOp::Ne, local)?;
    let mut rules = BTreeMap::from([
        (libc::SYS_socket, vec![others]),
        // A second way to all of this that no filter sees.
        (libc::SYS_io_uring_setup, Vec::new()),
    ]);
    if !starts {
        rules.insert(libc::SYS_execve, Vec::new());
        rules.insert(libc::SYS_execveat, Vec::new());
    }
    // Calls with the numbers of 32 bits end the program, and those of x32 are in no kernel of Doma.
    apply(rules, SeccompAction::Allow, refused())
}

fn refused() -> SeccompAction {
    SeccompAction::Errno(libc::EPERM as u32)
}

fn apply(rules: Rules, others: SeccompAction, these: SeccompAction) -> io::Result<()> {
    let filter = compile(rules, others, these)?;
    // Also sets no_new_privs, which the kernel asks for.
    seccompiler::apply_filter(&filter).map_err(io::Error::other)
}

fn compile(rules: Rules, others: SeccompAction, these: SeccompAction) -> io::Result<BpfProgram> {
    let arch = std::env::consts::ARCH
        .try_into()
        .map_err(io::Error::other)?;
    let filter = SeccompFilter::new(rules, others, these, arch).map_err(io::Error::other)?;
    filter.try_into().map_err(io::Error::other)
}
