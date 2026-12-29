//! Control Panel opens this property sheet on its own. The monitor can also
//! bring it up in front of its report. The same actions work from either place.

use crate::Monitor;
use doma_build_server::PORT;
use doma_toolkit::*;

pub(crate) fn server(app: &Monitor, cx: &ViewCx) -> View {
    let settings = &app.options;
    let gap = cx.look().size.builds.gap;
    let busy = app.busy.is_some() || !app.ready || app.reader.is_none();
    let mut here = vec![
        check_box("builds.enable", "Build server", settings.enabled)
            .first_focus()
            .disabled(busy),
        paragraph(
            "Let your other computers build Rust projects and run tests here while you’re signed in.",
        ),
    ];
    if let Some(code) = &settings.invitation {
        here.push(
            row([
                text("One-time code").rigid(),
                text_field("builds.invitation", code.as_str())
                    .name("One-time code")
                    .read_only()
                    .grow(),
            ])
            .gap(gap)
            .align(Align::Center),
        );
        here.push(text("Use this code within 10 minutes.").soft());
    } else {
        here.push(
            row([
                text("For connections outside Tailscale").cut_end().grow(),
                button("builds.invite", "Get a code").disabled(!settings.enabled || busy),
            ])
            .gap(gap)
            .align(Align::Center),
        );
    }
    let mut away = vec![];
    if let Some(problem) = &settings.warning {
        away.push(paragraph(problem).ink(Paint::No));
    } else if let Some(server) = &settings.remote {
        let address = if server.address.port() == PORT {
            server.address.ip().to_string()
        } else {
            server.address.to_string()
        };
        let name = format!("{}  ({address})", server.name);
        away.push(
            row([
                icon("computers", 16.0),
                label("builds.server", &name)
                    .strong()
                    .tooltip(&name)
                    .cut_end()
                    .grow(),
            ])
            .align(Align::Center)
            .gap(gap),
        );
        away.push(paragraph(
            "If this computer can’t reach the server, Cargo stops after a few seconds.",
        ));
    } else {
        away.push(paragraph("Send Rust builds to another computer. Cargo brings the results back here and runs tests on the server."));
    }
    let mut commands = vec![];
    if settings.remote.is_some() || settings.warning.is_some() {
        commands.push(button("builds.remove", "Remove").disabled(busy));
    }
    commands.push(button("builds.add-server", "Add remote build server…").disabled(busy));
    away.push(buttons(commands));
    let mut groups = vec![
        group("builds.local", "This computer", here).gap(gap),
        group("builds.remote", "Remote build server", away).gap(gap),
    ];
    if let Some(note) = app.busy {
        groups.push(label("builds.wait", note));
    }
    let content = scroll("builds.server-scroll", column(groups).gap(gap)).bar_when_needed();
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
    sheet("builds.properties", 0, ["General"], content, footer)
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
        text("One-time code (outside Tailscale)"),
        password_field("builds.code", app.options.code.as_str())
            .name("One-time code")
            .disabled(busy),
        paragraph("For a local network, choose Get a code on the build server and enter it here."),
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
                .disabled(busy || app.options.address.trim().is_empty()),
        ],
    )
}
