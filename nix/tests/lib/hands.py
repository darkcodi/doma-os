# For tests that sit in front of the computer: what is on the display, and a hand on the mouse and the keyboard. After
# `boots.py`. The machine needs `seen.nix` as its package.

import tempfile

# How long somebody would wait for anything on the display before they think that it is broken. This machine is slow.
SOON = 60


# --- Eyes


def screen(*steps: Any, user: str = "amber", patience: int = 2 * SOON) -> list[dict[str, Any]]:
    """Asks the desktop of this user, as `doma screen` does. One answer for each step."""
    request = shlex.quote(json.dumps({"version": 1, "id": 1, "steps": steps}))
    command = f"echo {request} | runuser -u {user} -- ask-screen"
    answer = json.loads(machine.succeed(command, timeout=timedelta(seconds=patience)))
    if not answer["ok"]:
        machine.screenshot("99-what-was-wrong")
        raise AssertionError(json.dumps(answer["failure"], indent=1)[:4000])
    return answer["results"]


def shows(
    window: str, until: dict[str, Any] | None = None, user: str = "amber", patience: int = SOON, **target: Any
) -> dict[str, Any]:
    """Waits until this control is there and is like `until`. Returns it."""
    step = {
        "do": "wait",
        "target": {"window": window, **target},
        "until": until or {},
        "timeout-ms": patience * 1000,
    }
    return screen(step, user=user, patience=patience + SOON)[0]["node"]


def windows(user: str = "amber") -> list[dict[str, Any]]:
    return screen({"do": "windows"}, user=user)[0]["windows"]


def desktop_is_up(user: str) -> None:
    """Waits until there is a desktop that answers."""
    machine.wait_until_succeeds(
        f"echo '{{\"version\":1,\"id\":1,\"steps\":[]}}' | runuser -u {user} -- ask-screen", timeout=PATIENCE
    )


def wait_for_window(app: str, user: str = "amber") -> dict[str, Any]:
    end = time.monotonic() + SOON
    while time.monotonic() < end:
        found = [window for window in windows(user) if window["app"] == app and window["visible"]]
        if found:
            return found[0]
        time.sleep(0.2)
    raise AssertionError(f"No window of {app} after {SOON} seconds: {[w['app'] for w in windows(user)]}")


def where(window: str, user: str = "amber", **target: Any) -> tuple[float, float]:
    """The middle of a control, on the display: once it isn't gray any more, nothing covers its window, and it has stopped
    moving, as in a list that is still being searched."""
    end = time.monotonic() + SOON
    before = None
    while True:
        bounds = shows(window, {"disabled": False}, user=user, **target)["bounds"]
        shown = [found for found in windows(user) if found["visible"]]
        # Another window could be in the way, and get the click. Bars are always in front, and have no tab.
        active = [found for found in shown if found["active"] and found["tab"]["width"]]
        front = [
            found["bounds"]
            for found in shown
            if found["app"] == window and (found in active or not active or not found["tab"]["width"])
        ]
        if front and (bounds, front[0]) == before:
            return (
                front[0]["x"] + bounds["x"] + bounds["width"] / 2,
                front[0]["y"] + bounds["y"] + bounds["height"] / 2,
            )
        before = (bounds, front[0]) if front else None
        titles = [found["title"] for found in active]
        assert time.monotonic() < end, f"{window} doesn't come to the front, or never rests. {titles} is there."
        time.sleep(0.2)


def pixels() -> tuple[bytes, bytes]:
    """The size of the display and the colors on it, as the machine shows them, three bytes for each pixel."""
    with tempfile.TemporaryDirectory() as folder:
        path = os.path.join(folder, "display.ppm")
        machine.send_monitor_command(f"screendump {path}")
        with open(path, "rb") as file:
            kind, size, _, found = file.read().split(b"\n", 3)
    assert kind == b"P6", kind
    return size, found


def photo(name: str) -> None:
    """A picture of the display, taken by the machine and not by Doma. Checks that there is something on it."""
    screen_settles()
    machine.screenshot(name)
    size, found = pixels()
    colors = {found[at : at + 3] for at in range(0, len(found) - 2, 3 * 97)}
    assert len(colors) > 30, f"{name}: the display of {size.decode()} shows only {len(colors)} colors"


def screen_settles() -> None:
    """Waits until nothing has moved for a moment."""
    # The account of whoever sits here. Only when nobody has signed in is it the greeter's.
    owner = "stat -c %U $(ls /run/user/1000/doma-seen.sock /run/user/*/doma-seen.sock 2> /dev/null | head -n 1)"
    user = machine.succeed(owner).strip()
    screen({"do": "settle", "quiet-ms": 400, "timeout-ms": SOON * 1000}, user=user)


# --- Hands


def mouse(*events: dict[str, Any]) -> None:
    """What the machine's mouse reports, as QEMU has it."""
    assert machine.qmp_client
    arguments: Any = {"events": list(events)}
    machine.qmp_client.send("input-send-event", arguments)


def point(at: tuple[float, float]) -> None:
    # The place on the whole display, from 0 to 32767.
    share = [round((place + 0.5) / side * 32767) for place, side in zip(at, DISPLAY)]
    mouse(*({"type": "abs", "data": {"axis": axis, "value": value}} for axis, value in zip("xy", share)))


# What virtio-gpu offers without being asked for anything else.
DISPLAY = (1280, 800)


def button(which: str, times: int = 1) -> None:
    for _ in range(times):
        for down in (True, False):
            mouse({"type": "btn", "data": {"button": which, "down": down}})


def click(window: str, which: str = "left", times: int = 1, **target: Any) -> None:
    """Goes to a control with the mouse, and clicks."""
    point(where(window, **target))
    button(which, times)


def press(keys: str) -> None:
    """Keys at the same time, by QEMU's names, such as `meta_l-q`."""
    machine.send_key(keys)


def close(window: str, **target: Any) -> None:
    """Closes a window of an app with the keyboard, once it is in front. `target` is anything in it."""
    where(window, **target)
    press("meta_l-q")
    end = time.monotonic() + SOON
    while any(found["app"] == window for found in windows()):
        assert time.monotonic() < end, f"{window} is still open"
        time.sleep(0.2)


# --- Signing in


def greeter() -> None:
    """Waits until somebody can type a password."""
    machine.wait_for_file("/run/doma-greeter/ready", timeout=PATIENCE)
    desktop_is_up("greeter")
    shows("greeter", {"focused": True}, user="greeter", id="greeter.password")


def sign_in(password: str = "amber") -> None:
    greeter()
    machine.send_chars(password + "\n")
    desktop_is_up("amber")
    wait_for_window("taskbar")
