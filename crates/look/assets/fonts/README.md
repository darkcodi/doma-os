# Fonts

| Files | What for | License | Source |
| --- | --- | --- | --- |
| `tahoma.ttf`, `tahomabd.ttf` | The interface. The free Tahoma of the Wine project, with pixel letters inside for small sizes. `tahoma.ttf` has [another 9](#the-9-in-tahomattf), and `tahomabd.ttf` isn't changed | LGPL 2.1 or later, [LGPL-2.1.txt](LGPL-2.1.txt) | [gitlab.winehq.org/wine/wine](https://gitlab.winehq.org/wine/wine), folder `fonts`: `tahoma.sfd` and `tahomabd.sfd` |
| `IBMPlexMono-*.ttf` | Terminal and code. Only Terminal uses the italic ones, so they aren't built into the programs | OFL 1.1, [OFL.txt](OFL.txt) | [github.com/IBM/plex](https://github.com/IBM/plex) |
| `IBMPlexSans*-*.ttf` | Letters that Tahoma doesn't have, such as Arabic, Hebrew, Hindi and Thai | OFL 1.1, [OFL.txt](OFL.txt) | [github.com/IBM/plex](https://github.com/IBM/plex) |

## The 9 in `tahoma.ttf`

**This file isn't the one of Wine.** Doma changed it on 27 December 2026. In the normal weight, the 9 was drawn badly: its bowl was too small, and it ended in a thick hook. Now it is the 6, turned upside down, as wide as before. Everything else is as Wine has it: all other letters, the pixel letters, the widths and the names. The changed file has the same license, the LGPL 2.1 or later.

[`examples/repair_nine.rs`](../../examples/repair_nine.rs) makes the file again from [the one of Wine](https://gitlab.winehq.org/wine/wine/-/blob/master/fonts/tahoma.ttf), whose SHA-256 begins with `f1e0bfc7`:

```sh
cargo run -p doma-look --example repair_nine -- wine/fonts/tahoma.ttf crates/look/assets/fonts/tahoma.ttf
```

Its tests put the old 9 back and compare the result with Wine's file, byte by byte.
