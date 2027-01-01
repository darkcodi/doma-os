//! Run just the generated call checks, without installing a program in the kernel.

use super::{Code, Inspection, Types};
use std::path::Path;

#[derive(Clone, Copy, Default)]
struct Task {
    compat: bool,
    call: i64,
    filter: bool,
}

fn accepts(reader: Task, child: Task) -> bool {
    let fields = Inspection {
        status: 4,
        syscall: 8,
        seccomp: 12,
    };
    let mut code = Code::default();
    fields.check(&mut code, "no");
    code.end(1).here("no").end(0);
    let bytes = code.bytes().unwrap();
    let mut registers = [0_i64; 11];
    registers[7] = 7;
    registers[9] = 9;
    let mut at = 0;
    loop {
        let op = &bytes[at..at + 8];
        let to = (op[1] & 15) as usize;
        let from = registers[(op[1] >> 4) as usize];
        let offset = u16::from_le_bytes([op[2], op[3]]);
        let n = i32::from_le_bytes(op[4..8].try_into().unwrap()) as i64;
        at += 8;
        match op[0] {
            0x61 => {
                let task = match from {
                    7 | 17 => reader,
                    9 | 19 => child,
                    _ => panic!("unknown task {from}"),
                };
                registers[to] = match (from, offset) {
                    (7 | 9, 4) => i64::from(task.compat) * 2,
                    (17 | 19, 8) => task.call,
                    (7 | 9, 12) => i64::from(task.filter) * 2,
                    _ => panic!("unknown field {offset}"),
                };
            }
            0xbf => registers[to] = from,
            0xb7 => registers[to] = n,
            0x85 if n == 175 => {
                registers[0] = registers[1] + 10;
                registers[1..=5].fill(-1);
            }
            0x95 => return registers[0] == 1,
            jump => {
                if match jump {
                    0x05 => true,
                    0x15 => registers[to] == n,
                    0x45 => registers[to] & n != 0,
                    0x55 => registers[to] != n,
                    _ => panic!("unknown instruction {jump}"),
                } {
                    at += usize::from(offset) * 8;
                }
            }
        }
    }
}

#[test]
fn only_a_read_during_a_filtered_exec() {
    let reader = Task {
        call: libc::SYS_process_vm_readv,
        ..Task::default()
    };
    let child = Task {
        filter: true,
        call: libc::SYS_execve,
        ..Task::default()
    };
    let short = Task {
        compat: true,
        ..child
    };
    for call in [
        libc::SYS_execve,
        libc::SYS_execveat,
        0x4000_0208,
        0x4000_0221,
    ] {
        assert!(accepts(reader, Task { call, ..child }));
        assert!(!accepts(reader, Task { call, ..short }));
    }
    for call in [11, 358] {
        assert!(accepts(reader, Task { call, ..short }));
        assert!(!accepts(reader, Task { call, ..child }));
    }
    let unfiltered = Task {
        filter: false,
        ..child
    };
    let waiting = Task {
        call: libc::SYS_read,
        ..child
    };
    let other_abi = Task {
        compat: true,
        ..reader
    };
    assert!(!accepts(reader, unfiltered));
    assert!(!accepts(reader, waiting));
    assert!(!accepts(other_abi, child));
    for call in [
        libc::SYS_ptrace,
        libc::SYS_process_vm_writev,
        libc::SYS_pidfd_getfd,
    ] {
        assert!(!accepts(Task { call, ..reader }, child));
    }
}

#[test]
fn inspection_fields_on_this_kernel() {
    let file = Path::new("/sys/kernel/btf/vmlinux");
    if file.exists() {
        let fields = Inspection::fields(&Types::read(file).unwrap()).unwrap();
        assert_ne!(fields.status, fields.seccomp);
        assert_eq!(
            fields.syscall as usize,
            std::mem::offset_of!(libc::user_regs_struct, orig_rax)
        );
    }
}
