# The handover

How the session manager starts a compositor, hands it the session, and takes the session back. The same steps happen at sign-in, after a crash, and when the desktop is [replaced in place](../../docs/ARCHITECTURE.md#replacing-the-desktop-in-place).

Usually, a build brings its own session manager, which [takes over](#8-another-session-manager) before the compositor of that build starts. But if it can't, the one from before stays. So an older session manager sometimes starts newer compositors, and after a visit in History it is the other way round. **Both sides must therefore go on understanding this page as it was before.** Lines, fields and options may be added. Neither side may rely on the other knowing them, and both ignore what they don't know.

The types are in `src/handover.rs`. They need nothing but serde:

```toml
doma-session-manager = { path = "../services/session-manager", default-features = false }
```

## 1. The start

```text
doma-compositor [options of this session, such as --backend headless --display 1440x900]
                --wayland-fd 9 --shell-fd 10 --desktop-fd 11 --ready-fd 12
                --state /home/ada/.local/state/doma/windows
                --keyboard us,de --keyboard-variant intl,
                [--screen-fd 13] [--screen-owner-fd 14] [--locked]
```

| Option | What it is |
| --- | --- |
| `--wayland-fd` | Listening socket for ordinary apps, without the private globals |
| `--shell-fd` | Listening socket for the parts of the desktop, `doma/wayland-shell`, with the private globals |
| `--desktop-fd` | Listening socket for JSON lines, `doma/desktop.sock` |
| `--screen-fd` | Listening socket for `doma screen`, on virtual screens only |
| `--screen-owner-fd` | The same for the owner of the screen alone, if whoever started the screen gave one |
| `--ready-fd` | Takes one line, see section 2 |
| `--state` | A folder of the compositor's own. It exists, and only the owner can read it |
| `--keyboard`, `--keyboard-variant` | The layouts that the system was built with, those in the profile once it has been read, or those of the greeter |
| `--locked` | The session is locked. **No window may be shown, not even in the first frame** |

They come from `session.toml` in the build that is started, so a build can rename its own options. Only `--locked` and `--screen-owner-fd` are added by the session manager and keep their names.

**The listening sockets belong to the session manager.** Three things follow:

- They exist before the compositor does, and after it has gone. Whoever connects in between waits in line.
- They are bound, listening and non-blocking already. Accept from them and nothing else: no `shutdown`, no `unlink`, no change of flags. Closing the descriptor is fine.
- A compositor that was given a descriptor never binds that path itself.

The descriptors arrive without close-on-exec. **Set it on each of them first**, before starting any program.

**When the app proxy runs**, it has the socket at `wayland-doma-0`. The compositor then gets another one as `--wayland-fd`, `doma/wayland-direct`. Nothing changes for the compositor, except that all third-party apps have the proxy's process ID. Doma's own apps connect to `doma/wayland-direct` themselves, so that they can still be told apart by their process.

**The environment** is the one the session manager was started in. In particular, `WAYLAND_DISPLAY` is the outer desktop when Doma runs nested. What the compositor starts itself needs `WAYLAND_DISPLAY=wayland-doma-0` and no outer `DISPLAY`.

## 2. Ready

One JSON object and a line break on `--ready-fd`, as soon as the first frame can be drawn. Then the compositor can close it.

| Line | Means |
| --- | --- |
| `{"x11":":1","pid":4711}` | Ready. `x11` is the display for older apps, if there is one. Other fields are welcome |
| `{"failed":"No display is connected."}` | It gives up. One plain sentence that the owner gets to read |

The compositor has 10 seconds from its start. If it exits first, takes longer or gives up, the start has failed. The other parts of the desktop start after this line.

## 3. The conversation

Right after starting the compositor, the session manager connects to `doma/desktop.sock` like any other program of Doma. It is the process that started the compositor, so `SO_PEERCRED` is `getppid()`. **Only that process may send the lines marked with a star.**

| From the session manager | What to do |
| --- | --- |
| `{"type":"hello","version":1,"app":"session","build":"…"}` | |
| `{"type":"watch","what":["lock","shortcuts","lid","full-screen"]}` | Send the present `lock` state, the `lid` and `full-screen` at once, then every change. Leave out what you don't know |
| `{"type":"set-shortcuts","list":[{"id":"Super+B","keys":"Super+B"}]}` * | Replaces the list. With `"locks":true`, the compositor also covers the session at once when it is pressed, so that nothing typed after it gets anywhere else. With `"always":true`, it also counts behind the lock screen. That is for the power button, which the lock screen gets otherwise, to ask what the computer should do |
| `{"type":"set-displays","request":2,"displays":[{"name":"…"}]}` * | Puts the displays where the profile has them. A list of `doma_profile::Display`, also of some that aren't plugged in, which the compositor remembers. Sent after every start, unless the profile has none. `projection` has [what several of them show](../../docs/ARCHITECTURE.md#displays-that-come-and-go), by the names of those that are plugged in together: `{"Example Beam 3 + eDP-1":"duplicate"}`. Without it, the compositor keeps what it knows |
| `{"type":"night-light","warmth":3400}` * | Colors all displays as warm as this, in kelvin. Without `warmth`, they are as usual. The session manager knows the times and sends this when one has come |
| `{"type":"set-keyboard","layouts":"us,de","variants":"intl,","keys":{"repeat-after":250}}` * | After the start, and when the owner has changed the layouts or how the keys behave. The layouts are written as in `--keyboard` and `--keyboard-variant`, and `keys` is `[keyboard]` of the profile. The one in use stays in use if it is still there, unless another one is the first now. If one doesn't exist, everything stays as it was |
| `{"type":"touchpad","on":false}` * | Turns the touchpad off or on, or the other way round without `on` |
| `{"type":"set-pointing","left-handed":false,"double-click":400,"mouse-speed":0,"pointer-size":24}` * | How mice, touchpads and TrackPoints behave, how large the pointer is, whether `Ctrl` twice shows it, and what a click does in Doma's windows: `doma_profile::Pointing`. Not all of it is here, and what is missing is as in a new profile. After every start, if the profile says something about it, and whenever that changes |
| `{"type":"lock","request":3}` * | Cover every display at once, without waiting for a lock screen. Answer with a `lock` line, also if the session was covered already. `done` is welcome and not needed |
| `{"type":"lock-screen","pid":4711}` * | This process is the lock screen. Let no other one lock or unlock |
| `{"type":"away","picture":300,"password":600,"displays-off":900,"sleep":1800}` * | What happens when nobody has touched the computer for so many seconds. A missing number means never. What is due by now happens at once. With `"after-sleep":true`, the compositor also locks whenever the computer has slept, unless that has happened before. It is missing if the owner has turned the password off |
| `{"type":"preview","request":4}` * | Shows the picture at once, without locking. The first touch takes it away. Answer with `done` |
| `{"type":"keep-awake","displays":true,"sleep":true}` * | What keeps the computer awake besides windows. `displays`: nothing of the line above happens, until the session is covered. `sleep`: all of it but sleeping |
| `{"type":"token","request":5,"app":"blender"}` * | `done` with `{"token":"…"}` |
| `{"type":"stay"}` * | The session ends. Every display keeps the picture that it has now, whatever its programs do, unless the session is covered. It also stays when the compositor has ended, until the next program has a picture of its own |

For a shortcut that does something to a window, the session manager opens a second connection. It asks for the `windows`, answers with `{"type":"window","id":7,"do":"close"}` and is gone. So it needn't follow every change of a title.

| To the session manager | When |
| --- | --- |
| `{"type":"lock","state":"covered"}` | On `watch`, on every change, and as the answer to `lock`. States: `open`, `covered`, `locked`, `abandoned`, which is covered without a lock screen, and `picture`, which the first touch opens again without a password |
| `{"type":"sleep"}` | Nobody has touched the computer for so long that it may sleep. The session manager asks logind |
| `{"type":"lock-screen-stuck","pid":4711}` | The lock screen hasn't locked within 10 seconds of its start, or hasn't answered for as long after a key was pressed. The session manager ends it and starts another one. The compositor waits twice as long each time |
| `{"type":"shortcut","id":"Super+B"}` | It was pressed. While the session is covered, only keys that are about the computer itself, such as the volume |
| `{"type":"touchpad","on":true}` | The answer to `touchpad`: how it is now. There is none without a touchpad. The session manager writes it to the profile |
| `{"type":"lid","closed":true,"alone":true}` | On `watch`, also on a computer without a lid, and on every change. `alone`: it is closed, and no other display is plugged in, so nobody sees anything. The compositor switches the displays off then. What else happens is up to the session manager, which holds logind back only if that isn't sleep. **It never does that with a compositor that doesn't send this line** |
| `{"type":"full-screen","on":true}` | On `watch`, and on every change: a window that somebody can see covers a whole display, such as a film. Small [sounds](../../docs/DESIGN.md#sounds) stay out of it |
| `{"type":"leave","how":"sign-out"}` | The session should end, for example because the outer window was closed. Same values as `Leave` on the bus |
| `{"type":"done","request":5,"ok":true,"result":{"token":"…"}}` | |

There is no `unlock`. Only a sign-in on the lock screen opens a session, and that is between the lock screen and the compositor.

## 4. Locked

The session manager remembers whether the session is locked, because it outlives every compositor. It must never believe that a covered session is open. So:

- **After `--locked`, the first state must not be `open`.** The start only counts once both the ready line and a covered state have arrived. A compositor that says `open` first is killed at once.
- **Write the `lock` line before the first covered frame, not after it.** If the compositor dies in between, the line has still arrived. The session manager reads everything a dead compositor left behind before it starts the next one.
- **Write `open` as soon as the lock screen unlocks**, before the lock screen gets its next answer. Otherwise it could exit first, and would be taken for crashed.
- **Answer `lock` within 5 seconds.** A compositor that doesn't is killed. The next one starts with `--locked`, so the session is covered either way.
- After `lock`, the session manager ignores `open` until it has seen another state. An `open` that was already on its way doesn't count.

| What happens | What follows |
| --- | --- |
| `Lock` on the bus, sleep, or `loginctl lock-session` | `lock` goes to the compositor, it covers, and the lock screen is started |
| The compositor covers by itself, after a program locked | It says so, and the lock screen is started if it isn't running |
| Nobody is there, and it is time for the picture | It says `picture` and covers. The lock screen is started and draws the picture. **The session isn't locked:** the first touch ends it, the compositor says `open`, and the lock screen is ended |
| Nobody is there, and it is time for the password | The compositor says `covered`, or `locked` if the lock screen shows its picture already. From then on it is like any other lock |
| The lock screen crashes | The compositor stays covered (`abandoned`). The session manager starts the lock screen again, as often as it takes |
| The lock screen hangs | The same, once the compositor has noticed. What was typed for it is lost |
| The compositor crashes | The next one starts with `--locked`, also if only the picture was there |

A build without a lock screen is never locked by the session manager, because nothing could open it again.

## 5. The end

**`SIGTERM` means: save, let go of the displays, exit with 0.** Don't unlock on the way out. The compositor has 10 seconds, and is killed after that. If the session manager dies, the compositor gets the same signal from the kernel.

The next compositor starts only after the last one has exited. Until then it couldn't get the graphics card.

## 6. Replacing

`Replace` on the bus names a new build. The session manager then takes these steps:

1. It checks that the build has a desktop that this session manager can start.
2. Doma's own apps and parts get `SIGTERM`, save, and exit. Then the compositor does. The app proxy stays. If it is only just starting, the session manager waits until it is ready, and if it has stopped, the next build starts its own.
3. The saved state is copied to `before/`, as this version left it. If the build has another session manager, that one [takes over](#8-another-session-manager) now.
4. The new compositor starts, with the same sockets, and with `--locked` if the session is locked.
5. Once it is ready, the parts and apps of the new build start and find their saved state.

If the new compositor fails to start, or stops within 10 seconds of being ready, all of that happens in the other direction: the previous build starts again. Its compositor finds the state it left itself. Apps keep the newest state, because unsaved work may be in it.

Going back needs the previous build to be on the disk still. The session manager doesn't see to that. The system's versions do, because the one before the current one always stays.

If a compositor stops at another time, the same build starts again: at once, then after a second. The third time in a row is too much, if it never ran for 10 seconds in between. The previous build then comes back if there was one, and otherwise the session ends at the greeter. The last try goes without anything that it could trip over: the saved state is put aside, and the keyboard is `us`.

## 7. Saved state

| Where | Whose |
| --- | --- |
| `~/.local/state/doma/windows/` | The compositor's, given as `--state` |
| `~/.local/state/doma/apps/<name>.json` | One of Doma's apps |
| `~/.local/state/doma/before/<number>/` | Copies of both from the last three replacements |

- Replace files in one step: write another one, `fsync`, rename.
- Ignore what you can't read, and have a default for everything that is missing. History also goes back, so the file may come from a newer version.
- An app can get another name (`src/names.rs`). Both sides know the earlier one, and what the app has saved is copied to the name that the next build uses. The compositor also writes its windows in the form of version 1, as long as somebody may go back to that.
- Where a window was may be forgotten. Unsaved work may not. An app writes it in a form that older versions can read, and saves it while it runs, not just at the end.

## 8. Another session manager

The session manager is replaced together with the desktop, in the moment in which nothing of it runs but the app proxy. **It stays the same process.** It becomes the other program with `exec`, so its children stay its children, and the sockets, the connection to the message bus and what holds up logind stay open. Whoever has called `Replace` gets the answer from the next one.

1. The old one starts the program of the new build beside itself, while the saved state is copied:

   ```text
   doma-session-manager --take-over 20 --answer-fd 21
   ```

   Descriptor 20 is a file with notes in JSON: everything the session manager knows (`Notes` in `src/successor.rs`). The new one reads them and loads the builds they name, but touches nothing. Then it writes `{"can":true}` to descriptor 21, or `{"can":false,"why":"…"}`, and ends. It has 5 seconds.
2. If it can, the old one waits until nobody waits for an answer that only it could give. It writes the notes once more and becomes `doma-session-manager --take-over 20`. The descriptors that the notes name stay open.
3. The new one starts its compositor, and goes on with [section 6](#6-replacing). If its build doesn't start, it goes back in the same way, also to the session manager from before.

**If it can't, is too old to know the options, or crashes, the old one stays.** The desktop is replaced all the same. Your changes then says that the rest of the update starts when you sign in again.

**If it fails in step 3 before it has taken everything over, it becomes the old one again**, and that one starts the new desktop. For this, the notes name the old program and all descriptors, and the new one keeps a copy of each until then. It works for errors and panics. If the new one is killed, the session ends.

Nothing that happens between the two is lost. `SIGTERM`, `SIGINT` and `SIGHUP` wait for the new one, and it asks logind whether the computer is about to sleep or to go down.

History also goes back, so an older session manager may read the notes of a newer one:

- Fields may be added. Both sides ignore what they don't know.
- Everything has a meaning if it is missing. Without a word about the lock, the session is locked.
- `version` goes up only when an older one couldn't go on from the notes. An older one refuses them then.
- `--take-over` and `--answer-fd` keep their names.
- An app that is open and has another name in the next build is named there in `left-out`, under that name.

## The other parts

- **Stop** on `SIGTERM`: save and exit with 0.
- **If the compositor goes away**, save and exit with 0. The session manager starts the part again once there is a compositor.
- **An app that the owner closes** exits with 0 too, and stays closed.
- **`WAYLAND_DISPLAY`** is the right socket for that program. Programs that a part of Doma starts must not inherit it. Start them with `Open` on the bus, which gives them the ordinary environment.
- **An app that runs already** gets `Activate` or `Open` of `org.freedesktop.Application`, at `os.doma.App.<app>`.

## The app proxy

It is started with `--listen-fd`, `--compositor` (the path of `doma/wayland-direct`) and `--ready-fd`, and writes a JSON object and a line break once it accepts apps. It survives a replacement and connects to that path again by itself. The path always exists, so a connection waits in line until the new compositor takes it.

`{"retires":true}` in that line says that it knows `SIGUSR1`: from then on it takes no new apps, and it exits with 0 once the last one that it has is closed. If the next build has another app proxy, the old one gets this signal, and the new one is started with the same `--listen-fd`. So for a while there can be several. One that doesn't say `retires` stays the only one until the next sign-in.
