//! What stands: a slider, a meter, and a row of them that scrolls sideways.

use std::{cell::RefCell, rc::Rc};

use doma_toolkit::*;

const APP: AppInfo = AppInfo {
    id: "upright",
    name: "Upright",
};

struct Mixer {
    value: f64,
    let_go: Rc<RefCell<usize>>,
    columns: usize,
}

impl App for Mixer {
    type Msg = ();

    fn windows(&self) -> Vec<WindowSpec> {
        vec![WindowSpec::new("mixer", "Mixer", 240.0, 200.0)]
    }

    fn view(&self, _: &str, _: &ViewCx) -> View {
        let one = |at: usize| {
            slider(
                format!("one.{at}"),
                format!("One {at}"),
                self.value,
                0.0..=100.0,
            )
            .upright()
        };
        let columns = row((0..self.columns).map(one)).gap(8.0);
        column([row([
            scroll_across("all", columns),
            meter_upright("level", "Level", 0.5).height(104.0),
        ])
        .align(Align::Start)])
        .padding(10.0)
    }

    fn event(&mut self, event: Event, _: &mut Cx<()>) {
        match event.what {
            What::Change(Value::Number(to)) => self.value = to.round(),
            What::Submit => *self.let_go.borrow_mut() += 1,
            _ => {}
        }
    }

    fn message(&mut self, _: (), _: &mut Cx<()>) {}
}

fn mixer(columns: usize) -> (Harness<Mixer>, Rc<RefCell<usize>>) {
    let let_go: Rc<RefCell<usize>> = Rc::default();
    let own = let_go.clone();
    let app = Harness::new(APP, move |_, _| Mixer {
        value: 40.0,
        let_go: own.clone(),
        columns,
    });
    (app, let_go)
}

fn shown(app: &Harness<Mixer>) -> f64 {
    app.node("one.0").value.unwrap().parse().unwrap()
}

#[test]
fn a_slider_that_stands_has_its_most_at_the_top() {
    let (mut app, let_go) = mixer(1);
    for (place, value) in [(0.02, 100.0), (0.5, 50.0), (0.98, 0.0)] {
        app.point_at("one.0", 0.5, place);
        app.press_button(MouseButton::Left);
        assert!((shown(&app) - value).abs() <= 1.0, "{}", shown(&app));
        app.release_button(MouseButton::Left);
    }
    assert_eq!(*let_go.borrow(), 3);
    app.press("End");
    app.press("Home");
    app.press("Up");
    assert_eq!(shown(&app), 5.0);
    app.press("PageUp");
    assert_eq!(shown(&app), 25.0);
    app.press("Down");
    assert_eq!(shown(&app), 20.0);
}

#[test]
fn taking_the_knob_beside_its_middle_doesnt_move_it() {
    let (mut app, _) = mixer(1);
    // The middle of the knob is at 40% of the way that it has.
    let height = app.node("one.0").bounds.height;
    let middle = (5.5 + (height - 11.0) * 0.6) / height;
    app.point_at("one.0", 0.4, middle + 3.0 / height);
    app.press_button(MouseButton::Left);
    app.release_button(MouseButton::Left);
    assert_eq!(shown(&app), 40.0);
}

#[test]
fn what_doesnt_fit_scrolls_and_comes_to_the_keyboard() {
    for scale in [1.0, 1.5, 2.0] {
        let (mut app, _) = mixer(8);
        app.set_scale(scale);
        let left = |app: &Harness<Mixer>| app.node("one.0").bounds.x;
        let before = left(&app);
        // The bar is below, and covers nothing.
        let (all, one) = (app.node("all").bounds, app.node("one.0").bounds);
        assert!(all.height > one.height, "{all:?} {one:?}");
        app.point_at("one.0", 0.5, 0.5);
        app.turn_wheel(1, Mods::NONE);
        // The first one is out of sight now.
        assert_eq!(left(&app), before);
        assert_eq!(app.node("one.0").bounds.width, 0.0);
        (0..8).for_each(|_| app.press("Tab"));
        let last = app.node("one.7");
        assert!(last.focused);
        assert!(last.bounds.x + last.bounds.width <= all.x + all.width);
    }
    // Without a bar, there is no room for one.
    let (app, _) = mixer(2);
    assert_eq!(
        app.node("all").bounds.height,
        app.node("one.0").bounds.height
    );
}
