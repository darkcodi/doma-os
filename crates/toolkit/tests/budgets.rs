//! What things cost, counted instead of timed: docs/PERFORMANCE.md. Counts are the same on every computer, so these
//! tests decide, and `examples/measure.rs` says how long it takes.

use std::time::Duration;

use doma_toolkit::*;

/// A list of any length, a number that changes and a wide empty space.
struct Table {
    rows: usize,
    selection: Selection,
    done: u32,
}

const TABLE: AppInfo = AppInfo {
    id: "table",
    name: "Table",
};

fn table(rows: usize) -> Harness<Table> {
    // The review of the layout costs more than the app.
    Harness::unreviewed(TABLE, move |_, _| Table {
        rows,
        selection: Selection::one(3),
        done: 0,
    })
}

impl App for Table {
    type Msg = ();

    fn windows(&self) -> Vec<WindowSpec> {
        vec![WindowSpec::new("main", "Table", 800.0, 600.0).min_size(800.0, 600.0)]
    }

    fn view(&self, _: &str, cx: &ViewCx) -> View {
        column([
            row([
                button("table.step", "Step"),
                label("table.done", self.done.to_string()).width(60.0),
            ])
            .gap(8.0)
            .padding(8.0),
            List::new("table.list", self.rows)
                .selection(&self.selection)
                .show(cx, |at| {
                    row([
                        icon("text", 16.0),
                        text(format!("Row {at}")).grow(),
                        text(format!("{at} KB")).soft(),
                    ])
                    .id(format!("table.row.{at}"))
                    .name(format!("Row {at}"))
                })
                .surface(Part::Sunk),
        ])
    }

    fn event(&mut self, event: Event, _: &mut Cx<()>) {
        match (event.id.as_str(), event.what) {
            ("table.step", What::Activate) => self.done += 1,
            ("table.list", What::Select(selection)) => self.selection = selection,
            _ => {}
        }
    }
}

/// What something costs.
fn cost(app: &mut Harness<Table>, act: impl FnOnce(&mut Harness<Table>)) -> Counts {
    app.picture();
    let before = app.counts();
    act(app);
    app.picture();
    let after = app.counts();
    Counts {
        wakeups: after.wakeups - before.wakeups,
        views: after.views - before.views,
        layouts: after.layouts - before.layouts,
        texts: after.texts - before.texts,
        frames: after.frames - before.frames,
        damaged_pixels: after.damaged_pixels - before.damaged_pixels,
    }
}

#[test]
fn when_nothing_changes_nothing_is_done() {
    let mut app = table(200);
    let still = cost(&mut app, |app| app.pass(Duration::from_secs(3600)));
    assert_eq!(still, Counts::default(), "an hour of nothing");
    // The pointer moves within one button.
    app.hover("table.step");
    let place = app.node("table.step").bounds;
    let moved = cost(&mut app, |app| app.move_to(place.x + 5.0, place.y + 5.0));
    assert_eq!((moved.views, moved.layouts, moved.frames), (0, 0, 0));
}

#[test]
fn a_small_change_costs_little_however_large_the_window_is() {
    let mut costs = Vec::new();
    for (width, height) in [(800.0, 600.0), (2560.0, 1440.0)] {
        let mut app = table(200);
        app.resize("main", width, height);
        app.click("table.step");
        let step = cost(&mut app, |app| {
            app.invoke("main", "table.step", "click", None).unwrap();
        });
        // Once to find out how much room it needs, and once for the room it gets.
        assert!(step.texts <= 2, "only the new number is laid out: {step:?}");
        costs.push(step.damaged_pixels);
    }
    assert!(costs[0] > 0 && costs[0] < 400, "{costs:?}");
    assert_eq!(costs[0], costs[1], "the size of the window doesn't matter");
}

#[test]
fn selecting_another_row_draws_two_rows() {
    let mut app = table(200);
    app.click("table.row.3");
    let step = cost(&mut app, |app| app.press("Down"));
    let row = app.node("table.row.4").bounds;
    // With the line between them.
    let two = (row.width * (row.height * 2.0 + 1.0)) as u64;
    assert!(
        step.damaged_pixels <= two,
        "{step:?}, and two rows are {two}"
    );
    assert_eq!((step.frames, step.texts), (1, 0));
}

#[test]
fn ten_thousand_rows_cost_as_much_as_fifty() {
    let costs: Vec<Counts> = [50, 10_000]
        .into_iter()
        .map(|rows| {
            let mut app = table(rows);
            app.scroll("table.list", 200.0);
            cost(&mut app, |app| app.scroll("table.list", 60.0))
        })
        .collect();
    assert_eq!(costs[0].views, costs[1].views);
    assert!(costs[1].texts <= costs[0].texts + 2, "{costs:?}");
    assert!(
        costs[1].texts <= 2 * 6,
        "only the rows that came in are new: {costs:?}"
    );
}

#[test]
fn over_days_nothing_piles_up() {
    let mut app = table(10_000);
    app.resize("main", 800.0, 2000.0);
    let round = |app: &mut Harness<Table>| {
        // Rows that were never seen before.
        app.scroll("table.list", 2000.0);
        app.click("table.step");
    };
    // Whatever is kept so that work is done once is kept after the first rounds.
    (0..3).for_each(|_| round(&mut app));
    let before = app.kept();
    (0..40).for_each(|_| round(&mut app));
    let after = app.kept();
    // The window shows more than a hundred rows at once.
    let (texts, letters) = after;
    assert!(texts < 2500, "{before:?} became {after:?}");
    assert!(letters <= before.1 + 12, "{before:?} became {after:?}");
}
