# Clicks through the installer on the live desktop.

# Whoever uses the live desktop. A shared setup doesn't say whose it is.
VISITOR = "visitor"


def disk_is_untouched() -> None:
    written = int(machine.succeed("cat /sys/block/vda/stat").split()[6])
    assert written == 0, f"{written} sectors of the disk were written"


def see(id: str, until: dict[str, Any] | None = None, patience: int = SOON) -> dict[str, Any]:
    return shows("installer", until, user=VISITOR, patience=patience, id=f"installer.{id}")


def choose(id: str) -> None:
    click("installer", user=VISITOR, id=f"installer.{id}")


def write(id: str, text: str) -> None:
    choose(id)
    machine.send_chars(text)


def install_doma(of_the_files: str, of_the_disk: str) -> None:
    """From the open installer until the computer goes off to restart. The passphrases open the file that came along, and
    the disk later on."""
    with subtest("Install Doma opens the installer, and the passphrase the file that came along"):
        see("status")
        write("files.passphrase", of_the_files + "\n")
        see("files.state", {"value": "ready"})
        photo("02-files")
        choose("next")

    with subtest("Computer, account, hardware, and the drive is checked"):
        see("computer.name")
        choose("next")
        write("account.full-name", "Amber Vale")
        choose("account.login")
        machine.send_key("ctrl-a")
        machine.send_chars("amber")
        write("account.password", "amber")
        write("account.repeat", "amber")
        photo("03-account")
        choose("next")
        see("hardware.list")
        choose("next")
        see("drive.state", {"value": "ready"}, patience=600)
        choose("next")

    with subtest("Nothing is written to the disk before the last question is answered"):
        choose("disk.1")
        photo("04-disk")
        choose("next")
        write("confirm.passphrase", of_the_disk)
        write("confirm.repeat", of_the_disk)
        photo("05-confirm")
        disk_is_untouched()
        choose("confirm.install")
        see("question.yes")
        photo("06-question")
        disk_is_untouched()
        choose("question.yes")

    with subtest("It installs without a network"):
        see("done", {"value": "done"}, patience=1500)
        photo("07-done")
        choose("restart")
        machine.wait_for_shutdown(timeout=PATIENCE)
