//! Control Panel and Build Monitor open the same property sheet.

use crate::{Monitor, Settings};
use doma_build_server::{BuildMode, PORT};
use doma_toolkit::*;

impl Settings {
    pub(super) fn can_connect(&self) -> bool {
        !self.address.trim().is_empty() && !self.code.trim().is_empty()
    }

    pub(super) fn destination(&self) -> String {
        match self.host.mode {
            _ if !self.host.enabled => "Build server off".into(),
            BuildMode::Local => "Local build server".into(),
            BuildMode::Normal => "Normal Cargo".into(),
            BuildMode::Remote => self.remote.as_ref().map_or_else(
                || "Remote server unavailable".into(),
                |r| format!("Remote builds on {}", r.name),
            ),
        }
    }
}

pub(crate) fn address_text(address: std::net::SocketAddr) -> String {
    if address.port() == PORT {
        address.ip().to_string()
    } else {
        address.to_string()
    }
}

fn general(app: &Monitor, cx: &ViewCx, busy: bool) -> View {
    let settings = &app.options;
    let host = &settings.host;
    let sizes = &cx.look().size;
    let gap = sizes.builds.gap;
    let indent = sizes.check.round + sizes.check.gap + 16.0 + gap;
    let disabled = !host.enabled || busy;
    let choice = |id: &str, glyph: &str, words: &str, mode| {
        radio_with(
            id,
            words,
            row([icon(glyph, 16.0), text(words)])
                .align(Align::Center)
                .gap(gap),
            host.mode == mode,
        )
    };
    let direct = choice(
        "builds.direct",
        "terminal",
        "Run Cargo normally on this computer",
        BuildMode::Normal,
    );
    let local = column([
        choice(
            "builds.local",
            "builds",
            "Use the local build server on this computer",
            BuildMode::Local,
        ),
        text("Reuse compiled code and see timings in Build Monitor.")
            .margins(0.0, 0.0, 0.0, indent),
    ])
    .gap(sizes.check.top);
    let remote = choice(
        "builds.remote",
        "computers",
        "Use a remote build server",
        BuildMode::Remote,
    )
    .disabled(settings.remote.is_none());
    let pair = if let Some(server) = &settings.remote {
        let address = address_text(server.address);
        let saved = format!("{}  ({address})", server.name);
        let inactive = host.mode != BuildMode::Remote;
        row([
            label("builds.server", &saved)
                .tooltip(&saved)
                .cut_end()
                .grow(),
            button("builds.remove", "Remove").disabled(inactive),
            button("builds.add-server", "Change server…").disabled(inactive),
        ])
        .align(Align::Center)
        .gap(gap)
    } else if let Some(address) = settings.preferred_remote {
        let saved = format!("{}  (pair again)", address_text(address));
        row([
            label("builds.server", &saved)
                .tooltip(&saved)
                .cut_end()
                .grow(),
            button("builds.remove", "Remove").disabled(host.mode != BuildMode::Remote),
            button("builds.add-server", "Add remote build server…"),
        ])
        .align(Align::Center)
        .gap(gap)
    } else {
        row([
            text("No server has been added.").grow(),
            button("builds.add-server", "Add remote build server…"),
        ])
        .align(Align::Center)
        .gap(gap)
    };
    let away = column([remote, pair.margins(0.0, 0.0, 0.0, indent)]);
    let my_jobs = group(
        "builds.jobs",
        "My Cargo builds and tests",
        [radios(
            "builds.route",
            "Run builds and tests",
            [direct, local, away],
        )
        .gap(gap)],
    )
    .disabled(disabled);
    let pairing = if let Some(code) = &settings.invitation {
        row([
            text("One-time code").rigid(),
            text_field("builds.invitation", code.as_str())
                .name("One-time code")
                .read_only()
                .grow(),
            text("Valid for 10 minutes").rigid(),
        ])
    } else {
        row([
            text("Each new computer needs a one-time code.").grow(),
            button("builds.invite", "Get a code").disabled(!host.incoming),
        ])
    };
    let other_jobs = group(
        "builds.incoming",
        "Builds from other computers",
        [
            check_box(
                "builds.enable",
                "Allow other computers to build and run tests here",
                host.incoming,
            ),
            pairing.align(Align::Center).gap(gap).margins(
                0.0,
                0.0,
                0.0,
                sizes.check.size + sizes.check.gap,
            ),
        ],
    )
    .gap(sizes.check.top)
    .disabled(disabled);
    let head = check_box("builds.master", "Enable build server", host.enabled)
        .first_focus()
        .disabled(busy);
    let mut groups = vec![head, my_jobs, other_jobs];
    if let Some(problem) = &settings.warning {
        groups.push(paragraph(problem).ink(Paint::No));
    }
    if let Some(note) = app.busy {
        groups.push(label("builds.wait", note));
    }
    scroll("builds.server-scroll", column(groups).gap(gap)).bar_when_needed()
}

pub(crate) fn server(app: &Monitor, cx: &ViewCx) -> View {
    let busy = app.busy.is_some() || !app.ready || app.reader.is_none();
    let settings = &app.options;
    let content = match settings.page {
        1 => settings.tree(cx).disabled(busy),
        2 => settings.resources.limits(app, cx).disabled(busy),
        3 => settings.resources.permissions(app, cx).disabled(busy),
        _ => general(app, cx, busy),
    };
    let mut footer = vec![];
    if !app.main {
        footer.push(button("builds.monitor", "Build Monitor").disabled(busy));
    }
    footer.push(
        button("builds.done", "Close")
            .on_escape()
            .on_return()
            .disabled(app.busy.is_some()),
    );
    sheet(
        "builds.properties",
        settings.page,
        ["General", "Build tools", "Limits", "Permissions"],
        content,
        footer,
    )
}

pub(crate) fn add(app: &Monitor) -> View {
    let busy = app.busy.is_some();
    let gap = Look::built_in().size.builds.gap;
    let mut form = vec![
        text("IP address of the build server"),
        text_field("builds.ip", app.options.address.as_str())
            .name("IP address")
            .first_focus()
            .disabled(busy),
        paragraph(
            "On the same Tailscale account, enter the other computer’s Tailscale IP address.",
        ),
        text("One-time code"),
        password_field("builds.code", app.options.code.as_str())
            .name("One-time code")
            .disabled(busy),
        paragraph("Choose Get a code on the build server. Enter the code here within 10 minutes."),
    ];
    if busy {
        form.push(text("Connecting…"));
    }
    dialog(
        "computers",
        [column(form).gap(gap)],
        [
            button("builds.back", "Cancel").on_escape().disabled(busy),
            button("builds.connect", "Connect")
                .on_return()
                .disabled(busy || !app.options.can_connect()),
        ],
    )
}
