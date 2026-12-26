# The design

This is how Doma looks: a picture of the desktop that clicks. The owner [approved it](../docs/DECISIONS.md#the-product) on 24 December 2026.

Open `index.html` in any browser. It needs no network and contains none of Doma's own code, only data made up for it.

- Windows move, resize and stack. Menus open, and the README's example works from **Install** to **Push**.
- Add `#scene=` and a name to the address to start somewhere else: `desktop`, `laptop`, `keys`, `files`, `search`, `software`, `tray`, `settings`, `preview`, `sources`, `unlock`, `greeter`, `lock`, `welcome` or `thirdparty`.
- Browsers keep some keys to themselves. `Ctrl + Space` opens Search, and `Alt` works in place of `Super`.

The colors, sizes, icons and wallpapers that Doma's programs use are in [`crates/look`](../crates/look). Where a program and this picture differ, the picture is right.

A change to the design is made here first, and the owner approves it.
