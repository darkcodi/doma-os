use super::*;
use doma_who::fake::{SESSION, SHELL, proc, terminal};
use std::{os::unix::net::UnixStream, process::Stdio};
use tokio::{process::Command, time::timeout};

const SYSTEM: &str = r#"{"owner":"sam","uid":1000,"version":1,"computer":"here"}"#;
const SAM: &str = "sam:x:1000:100:Sam:/home/work:/bin/sh";

#[test]
fn only_one_matching_account_can_supply_the_group_and_home() -> Result<()> {
    let account = Account::read(SYSTEM, &format!("root:x:0:0::/root:/bin/sh\n{SAM}\n"))?;
    assert_eq!((account.uid, account.gid), (1000, 100));
    assert_eq!(account.home, PathBuf::from("/home/work"));
    for change in [
        SAM.to_owned(),
        SAM.replace("sam", "other"),
        SAM.replace("1000", "1001"),
        SAM.replace("1000", "bad"),
        "sam:x:1000".to_owned(),
    ] {
        assert!(Account::read(SYSTEM, &format!("{SAM}\n{change}")).is_err());
    }
    for (from, to) in [
        (":100:", ":0:"),
        (":100:", ":4294967295:"),
        ("1000", "+1000"),
        ("/home/work", "home/work"),
        ("/home/work", "/"),
        ("/home/work", "/home/../root"),
        ("/home/work", "/home//work"),
        ("/home/work", "/home/work\0"),
        ("sam", "other"),
    ] {
        assert!(
            Account::read(SYSTEM, &SAM.replace(from, to)).is_err(),
            "{to}"
        );
    }
    for system in [
        "{}",
        r#"{"owner":"sam","version":1,"uid":0}"#,
        r#"{"owner":"sam","version":1,"uid":1000,"uid":1000}"#,
        r#"{"owner":"sam","version":2,"uid":1000}"#,
    ] {
        assert!(Account::read(system, SAM).is_err());
    }
    Ok(())
}

#[test]
fn only_the_installed_manager_started_by_sign_in_counts() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let installed = folder.path().join("bin");
    fs::create_dir(&installed)?;
    let path = installed.join("doma-session-manager");
    fs::write(&path, "")?;
    let mut made = terminal(SHELL);
    let index = made.iter().position(|p| p.pid == SESSION).unwrap();
    made[index].file = path.to_str().unwrap();
    let read = |all: &[_]| Reader::new(proc(folder.path(), all), vec![installed.clone()]);
    let chain = read(&made).of_pid(SESSION).unwrap();
    assert_eq!(session(&chain, 1000)?, SESSION as u32);
    assert!(session(&chain, 1001).is_err());
    assert!(session(&read(&made).of_pid(SHELL).unwrap(), 1000).is_err());
    for case in 0..4 {
        let mut changed = made.clone();
        let manager = &mut changed[index];
        match case {
            0 => manager.parent = 1,
            1 => manager.file = "/tmp/doma-session-manager",
            2 => manager.environment = &["LD_PRELOAD=other"],
            _ => manager.limit = doma_who::MARK,
        }
        assert!(
            read(&changed)
                .of_pid(SESSION)
                .is_none_or(|chain| session(&chain, 1000).is_err())
        );
    }
    Ok(())
}

#[tokio::test]
async fn recheck_the_login_before_requesting_the_display_or_an_answer() -> Result<()> {
    let (control, _other) = UnixStream::pair()?;
    let login = Login {
        manager: other_end(control.as_fd())?,
        account: Account::read(SYSTEM, SAM)?,
    };
    let result: Result<()> = login
        .during(async {
            panic!("An unrelated manager reached the installed launch.");
        })
        .await;
    assert!(result.is_err());
    Ok(())
}

#[tokio::test]
async fn an_unrelated_peer_is_refused_and_exit_interrupts_a_pending_question() -> Result<()> {
    let (control, _other) = UnixStream::pair()?;
    let held = other_end(control.as_fd())?;
    let account = Account::read(SYSTEM, SAM)?;
    assert!(verify(held.as_fd(), &account).is_err());
    assert!(verify(control.as_fd(), &account).is_err());
    let mut child = Command::new("cat")
        .stdin(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let manager = doma_who::hold(child.id().unwrap().try_into()?).unwrap();
    let waiting = while_alive(manager.as_fd(), async {
        drop(child.stdin.take());
        std::future::pending::<Result<()>>().await
    });
    assert!(timeout(super::super::LIMIT, waiting).await?.is_err());
    assert!(child.wait().await?.success());
    assert!(registered_peer(manager.as_fd(), std::process::id()).is_err());
    Ok(())
}
