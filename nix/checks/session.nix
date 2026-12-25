# What all of Doma's programs find on a real system, and not only on a virtual screen: PAM for the lock screen, and a
# message bus that starts them when somebody asks.
{
  vm,
  desktop,
  lib,
  ...
}:
{
  name = "doma-session";
  nodes.machine =
    { pkgs, ... }:
    {
      imports = [ vm ];
      doma.package = lib.mkForce desktop;
      environment.systemPackages = [ pkgs.foot ];
      services.greetd.settings.default_session.command =
        lib.mkForce "${pkgs.greetd}/bin/agreety --cmd /run/current-system/sw/bin/bash";
    };

  testScript = ''
    import json
    import shlex


    def as_owner(command: str) -> str:
        environment = "XDG_RUNTIME_DIR=/run/user/1000 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus"
        return f"runuser -u amber -- env {environment} bash -c {shlex.quote(command)}"


    def check_password(password: str) -> tuple[int, str]:
        answer = shlex.quote(json.dumps({"answer": password}))
        status, said = machine.execute(as_owner(f"echo {answer} | doma-check-password"))
        lines = [json.loads(line) for line in said.splitlines()]
        print(lines)
        return status, lines[-1]["say"]


    machine.start()
    machine.wait_for_unit("multi-user.target")

    with subtest("The lock screen can tell the right password from a wrong one"):
        assert check_password("amber") == (0, "granted")
        status, said = check_password("ember")
        assert status != 0 and said == "denied", said

    with subtest("An app for a terminal finds the one that is installed"):
        machine.succeed("test -x /run/current-system/sw/bin/xdg-terminal-exec")
        assert "foot" in machine.succeed(as_owner("xdg-terminal-exec --print-cmd=' ' true"))

    machine.succeed("systemctl start user@1000.service")

    with subtest("The bus knows every program that it has to start"):
        listed = json.loads(machine.succeed(as_owner("busctl --user --activatable --json=short list")))
        names = {entry["name"] for entry in listed}
        for name in [
            "os.doma.Profile",
            "os.doma.Confirm",
            "org.freedesktop.Notifications",
            "org.freedesktop.impl.portal.desktop.doma",
        ]:
            assert name in names, names

    with subtest("Asking for the profile starts its service, through systemd"):
        answer = machine.succeed(as_owner(
            "busctl --user call os.doma.Profile /os/doma/Profile os.doma.Profile1 Setup 2>&1 || true"
        ))
        # There is no profile yet, and the service says so itself.
        assert "profile" in answer, answer
        machine.succeed(as_owner("systemctl --user is-active doma-profile-service.service"))
        limit = machine.succeed(as_owner("systemctl --user show -P MemoryHigh doma-profile-service.service"))
        assert limit.strip() == str(512 * 1024 * 1024), limit
  '';
}
