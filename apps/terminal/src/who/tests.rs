//! A made-up `/proc`, because no test may be root.

use std::os::unix::fs::symlink;

use tempfile::TempDir;

use super::*;

const ANA: u32 = 1000;
const KEYBOARD: &str = "/dev/pts/3";

/// A computer on which a shell with the number 100 has a terminal, and is in front of it.
struct Computer(TempDir);

/// Its number, who has started it, its group and its session.
type Place = (i32, i32, i32, i32);

impl Computer {
    fn new() -> Computer {
        let computer = Computer(tempfile::tempdir().unwrap());
        computer.write("self/uid_map", "         0          0 4294967295\n");
        computer.runs((100, 1, 100, 100), "bash", ANA, &["-bash"]);
        computer
    }

    fn write(&self, what: &str, text: &str) {
        let file = self.0.path().join(what);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    fn runs(&self, place: Place, name: &str, user: u32, line: &[&str]) {
        self.reads(place, name, user, line, KEYBOARD);
    }

    /// One that reads from somewhere else than the keyboard.
    fn reads(&self, place: Place, name: &str, user: u32, line: &[&str], from: &str) {
        let (pid, parent, group, _) = place;
        self.write(&format!("{pid}/cmdline"), &(line.join("\0") + "\0"));
        self.write(
            &format!("{pid}/status"),
            &format!("Name:\t{name}\nUid:\t{user}\t0\t0\t0\nGid:\t100\t100\t100\t100\n"),
        );
        self.write(&format!("{pid}/task/{pid}/children"), "");
        // Whoever sees another terminal has the keyboard there.
        self.stat(place, name, group, 1);
        let children = self
            .0
            .path()
            .join(format!("{parent}/task/{parent}/children"));
        if let Ok(others) = fs::read_to_string(&children) {
            fs::write(children, format!("{others}{pid} ")).unwrap();
        }
        fs::create_dir_all(self.0.path().join(format!("{pid}/fd"))).unwrap();
        symlink(from, self.0.path().join(format!("{pid}/fd/0"))).unwrap();
    }

    fn stat(&self, (pid, parent, group, session): Place, name: &str, front: i32, threads: u32) {
        self.write(
            &format!("{pid}/stat"),
            &format!(
                "{pid} ({name}) S {parent} {group} {session} 34819 {front} 4194304 1 2 3 4 5 6 7 8 20 0 {threads} 0 99 1\n"
            ),
        );
    }

    fn seen(&self, front: i32) -> Seen {
        let facts = Facts {
            proc: self.0.path().into(),
            groups: self.0.path().join("groups"),
            made_up: None,
        };
        facts.who(100, front)
    }

    fn who(&self, front: i32) -> Who {
        self.seen(front).who
    }
}

fn root(program: &str) -> Who {
    Who::Root(Some(program.into()))
}

fn away(computer: &str) -> Who {
    Who::Away(computer.into())
}

#[test]
fn a_shell_and_its_programs_are_nothing_special() {
    let computer = Computer::new();
    assert_eq!(computer.seen(100), Seen::default());
    computer.runs((110, 100, 110, 100), "vim", ANA, &["vim"]);
    assert_eq!(computer.who(110), Who::Person);
    // It ends without a word, if a script goes on after it.
    assert_eq!(computer.seen(110).until, Some(110));
    // These may do as root does for a moment, and the person still runs them.
    computer.runs((120, 100, 120, 100), "passwd", ANA, &["passwd"]);
    assert_eq!(computer.who(120), Who::Person);
}

#[test]
fn sudo_is_root_once_it_runs_something() {
    let computer = Computer::new();
    computer.runs((110, 100, 110, 100), "sudo", 0, &["sudo", "-i"]);
    let waits = computer.seen(110);
    assert_eq!((waits.who, waits.asks), (Who::Person, true));
    // It puts a terminal of its own between itself and the shell.
    computer.runs((111, 110, 111, 111), "sudo", 0, &["sudo", "-i"]);
    assert!(computer.seen(110).asks);
    computer.runs((112, 111, 111, 111), "bash", 0, &["-bash"]);
    let shell = computer.seen(110);
    assert_eq!((shell.who, shell.asks), (Who::Root(None), false));
    // And what the shell runs in there.
    computer.runs(
        (113, 112, 113, 111),
        "systemctl",
        0,
        &["systemctl", "status"],
    );
    computer.stat((111, 110, 111, 111), "sudo", 113, 1);
    assert_eq!(computer.who(110), root("systemctl"));
    assert_eq!(computer.seen(110).until, Some(113));
}

#[test]
fn sudo_for_somebody_else_is_not_root() {
    let computer = Computer::new();
    computer.runs((110, 100, 110, 100), "sudo", 0, &["sudo", "-u", "postgres"]);
    computer.runs((111, 110, 111, 111), "sudo", 0, &["sudo"]);
    computer.runs((112, 111, 111, 111), "psql", 71, &["psql"]);
    assert_eq!(computer.who(110), Who::Person);
}

#[test]
fn root_is_found_in_a_pipe_and_in_a_script() {
    let computer = Computer::new();
    // `echo` has ended already, and the group is still called after it.
    computer.runs((111, 100, 110, 100), "sudo", 0, &["sudo", "tee", "file"]);
    computer.runs((112, 111, 110, 100), "tee", 0, &["tee", "file"]);
    assert_eq!(computer.who(110), root("tee"));

    computer.runs((120, 100, 120, 100), "deploy.sh", ANA, &["sh", "deploy.sh"]);
    computer.runs((121, 120, 120, 100), "make", ANA, &["make"]);
    computer.runs((122, 121, 120, 100), "mkfs.ext4", 0, &["mkfs.ext4"]);
    assert_eq!(computer.who(120), root("mkfs.ext4"));
    // In the background, it doesn't have the keyboard.
    assert_eq!(computer.who(100), Who::Person);
}

#[test]
fn su_gives_the_terminal_to_its_shell() {
    let computer = Computer::new();
    computer.runs((110, 100, 110, 100), "su", ANA, &["su"]);
    assert!(computer.seen(110).asks);
    computer.runs((111, 110, 111, 100), "zsh", 0, &["zsh"]);
    assert_eq!(computer.who(111), Who::Root(None));
}

#[test]
fn run0_leads_to_the_unit_that_it_started() {
    let computer = Computer::new();
    computer.runs((110, 100, 110, 100), "run0", ANA, &["run0"]);
    assert!(computer.seen(110).asks);
    computer.runs((900, 1, 900, 900), "bash", 0, &["-bash"]);
    computer.write("groups/user.slice/run-p1101-i1.service/cgroup.procs", "1\n");
    assert_eq!(computer.who(110), Who::Person);
    computer.write(
        "groups/user.slice/run-p110-i111.service/cgroup.procs",
        "900\n",
    );
    assert_eq!(computer.who(110), Who::Root(None));
}

#[test]
fn root_of_a_container_is_nobody_here() {
    let computer = Computer::new();
    // The kernel says who that is outside: Ana, or a number that is nobody's.
    computer.runs((110, 100, 110, 100), "podman", ANA, &["podman", "run"]);
    computer.runs((111, 110, 110, 100), "bash", ANA, &["bash"]);
    computer.runs((112, 111, 110, 100), "apt", 100_099, &["apt"]);
    assert_eq!(computer.who(110), Who::Person);
    // And if Terminal is in there itself, all numbers are those of the container.
    computer.runs((120, 100, 120, 100), "bash", 0, &["bash"]);
    assert_eq!(computer.who(120), Who::Root(None));
    computer.write("self/uid_map", "0 1000 1\n");
    assert_eq!(computer.who(120), Who::Person);
}

#[test]
fn ssh_says_which_computer() {
    let computer = Computer::new();
    computer.runs(
        (110, 100, 110, 100),
        "ssh",
        ANA,
        &["ssh", "-p", "22", "server"],
    );
    assert_eq!(computer.who(110), away("server"));
    assert_eq!(computer.seen(110).until, Some(110));
    // What `sudo` runs there is still on the other computer. Nobody may ask what a program of root reads.
    computer.runs((120, 100, 120, 100), "sudo", 0, &["sudo", "ssh", "nas"]);
    computer.runs((121, 120, 121, 121), "sudo", 0, &["sudo", "ssh", "nas"]);
    computer.runs((122, 121, 121, 121), "ssh", 0, &["ssh", "nas"]);
    fs::remove_file(computer.0.path().join("122/fd/0")).unwrap();
    assert_eq!(computer.who(120), away("nas"));
}

#[test]
fn ssh_as_a_pipe_is_no_other_computer() {
    let computer = Computer::new();
    let line = ["ssh", "git@github.com", "git-receive-pack 'shop.git'"];
    computer.runs((110, 100, 110, 100), "git", ANA, &["git", "push"]);
    computer.reads((111, 110, 110, 100), "ssh", ANA, &line, "pipe:[4711]");
    assert_eq!(computer.who(110), Who::Person);
    // Also if nobody may ask what it reads.
    fs::remove_file(computer.0.path().join("111/fd/0")).unwrap();
    assert_eq!(computer.who(110), Who::Person);
    computer.reads(
        (120, 100, 120, 100),
        "ssh",
        ANA,
        &["ssh", "server"],
        "/home/ana/work.sh",
    );
    assert_eq!(computer.who(120), Who::Person);
}

#[test]
fn a_program_with_threads_starts_others_from_each_of_them() {
    let computer = Computer::new();
    computer.runs((110, 100, 110, 100), "task", ANA, &["task", "deploy"]);
    computer.stat((110, 100, 110, 100), "task", 110, 8);
    computer.runs((130, 1, 110, 100), "useradd", 0, &["useradd"]);
    computer.write("110/task/114/children", "130 ");
    assert_eq!(computer.who(110), root("useradd"));
}

#[test]
fn a_large_build_is_not_read_to_the_end() {
    let computer = Computer::new();
    computer.runs((110, 100, 110, 100), "make", ANA, &["make"]);
    for pid in 1000..1600 {
        computer.runs((pid, 110, 110, 100), "cc", ANA, &["cc"]);
    }
    assert_eq!(computer.who(110), Who::Person);
    // What was started by hand is found before all of them.
    computer.runs(
        (120, 100, 120, 100),
        "sudo",
        0,
        &["sudo", "nixos-rebuild-ng"],
    );
    let name = "nixos-rebuild-n";
    let line = ["/run/current-system/sw/bin/nixos-rebuild-ng", "switch"];
    computer.runs((121, 120, 120, 100), name, 0, &line);
    assert_eq!(computer.who(120), root("nixos-rebuild-ng"));
}

#[test]
fn names_cannot_lie_about_the_rest() {
    let computer = Computer::new();
    let name = "x) S 1 1 1 1 1 (";
    computer.runs((110, 100, 110, 100), name, 0, &["\u{202e}toor\n"]);
    assert!(matches!(computer.who(110), Who::Root(Some(_))));
    computer.runs(
        (120, 100, 120, 100),
        "ssh",
        ANA,
        &["ssh", "\u{1b}[31mser\u{202e}ver"],
    );
    assert_eq!(computer.who(120), away("[31mserver"));
    // One that has ended, and whose number is still taken.
    computer.runs((130, 100, 130, 100), "tee", 0, &["tee"]);
    computer.write(
        "130/stat",
        "130 (tee) Z 100 130 100 34819 130 0 0 0 0 0 0 0 0 0 20 0 1 0\n",
    );
    assert_eq!(computer.who(130), Who::Person);
    // Gone in between, and numbers that nobody has.
    assert_eq!(
        computer.seen(4711),
        Seen {
            until: None,
            ..Seen::default()
        }
    );
    computer.write("100/stat", "nonsense");
    assert_eq!(computer.seen(100), Seen::default());
}

#[test]
fn the_name_is_the_one_that_was_typed() {
    let host = |read: fn(&[String]) -> Option<String>, line: &str| {
        let line: Vec<String> = line.split(' ').map(String::from).collect();
        read(&line)
    };
    for (line, name) in [
        ("server", "server"),
        ("ana@server", "ana@server"),
        ("-p 2222 server", "server"),
        ("-p2222 -tA server htop -p 1", "server"),
        ("-vi key -o User=ana server", "server"),
        ("-l root server", "root@server"),
        ("server -lroot uptime", "root@server"),
        ("-l root ana@server", "ana@server"),
        ("-- server -N", "server"),
        ("ssh://ana@server:2222/", "ana@server:2222"),
        ("server uptime -N", "server"),
        ("-J bastion 10.0.0.7", "10.0.0.7"),
    ] {
        assert_eq!(host(ssh, line).as_deref(), Some(name), "ssh {line}");
    }
    // Tunnels, and questions to the program itself.
    for line in [
        "-N -L 80:web:80 server",
        "server -N",
        "-fN server",
        "-W [db]:22 server",
        "-G server",
        "-V",
        "-v",
        "",
    ] {
        assert_eq!(host(ssh, line), None, "ssh {line}");
    }
    let mosh_line = |line: &str| mosh(&[format!("-# {line} |"), "10.0.0.7".into(), "60001".into()]);
    assert_eq!(mosh_line("ana@server").as_deref(), Some("ana@server"));
    assert_eq!(
        mosh_line("--ssh=ssh -p 22 -p 60001 server tmux").as_deref(),
        Some("server")
    );
    assert_eq!(mosh_line("-- server").as_deref(), Some("server"));
    assert_eq!(mosh(&["10.0.0.7".into(), "60001".into()]), None);
    assert_eq!(host(eternal, "-p 2022 server").as_deref(), Some("server"));
    assert_eq!(
        host(eternal, "server:2022 -c htop").as_deref(),
        Some("server:2022")
    );
    assert_eq!(host(eternal, "-v --host server").as_deref(), Some("server"));
    assert_eq!(host(eternal, "-N server"), None);
}
