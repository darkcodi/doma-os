# Browser preview

An experiment: someone clicks your link and your desktop opens in a browser tab, with nothing to install. If they like it, they import the profile into Doma.

This page is about the real Doma in a tab. The demo that comes first, in [M9](ROADMAP.md#m9-one-click-to-doma), is a picture of the desktop that clicks.

Nothing in the [roadmap](ROADMAP.md) depends on this. It can start once profiles can be shared, after [M6](ROADMAP.md#m6-a-desktop-from-a-link).

## Why it might work

Doma's compositor has to run nested inside another Wayland desktop anyway, for development. A browser tab can be that other desktop. [TryNix](https://trynix.dev/) runs [Weston and Sway in a tab](https://github.com/fzakaria/trynix/blob/main/docs/gui.md) this way. Whether Doma's compositor can do the same is unknown: a third one, labwc, fails to start there because it asks for a graphics device the page doesn't have.

## The experiment

1. **Build a demo.** Build a shareable profile snapshot for `aarch64-linux`. Publish only the reviewed programs and files it needs, free of secrets, to a signed cache.
2. **Run it in a page.** Start Doma in [Unkernel](https://github.com/pithings/unkernel), a Linux kernel compiled to WebAssembly, as a nested client of [wland](https://github.com/pithings/wland), a Wayland compositor for web pages. Draw in software at first, so no graphics device is needed.
3. **Use it.** Type, drag a window and change the wallpaper. Measure the download size, memory, time to the first frame and input delay.

Boot tests stay in a full VM. A browser tab proves nothing about booting.

The demo is built for `aarch64` because Unkernel runs programs for that processor.

## Alternatives

| Alternative | Fit |
| --- | --- |
| [WebVM](https://github.com/leaningtech/webvm) | Its CheerpX engine emulates Linux system calls and has shown Xorg. Less suitable for a Wayland compositor |
| [v86_64](https://github.com/portlandhodl/v86_64) | Boots x86-64 systems locally. Experimental, with at most 4 GiB of memory and no 3D graphics |
| QEMU/KVM and [noVNC](https://github.com/novnc/noVNC) | Runs full NixOS in a disposable VM on a server, and shows it in the browser. Works for certain, but somebody has to run the server |
